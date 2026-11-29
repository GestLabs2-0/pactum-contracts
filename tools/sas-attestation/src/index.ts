import crypto from "crypto";
import fs from "fs";
import path from "path";
import {
	type Address,
	type Instruction,
	type KeyPairSigner,
	address,
	appendTransactionMessageInstructions,
	assertIsFullySignedTransaction,
	assertIsSendableTransaction,
	assertIsSignature,
	assertIsTransactionWithinSizeLimit,
	compileTransaction,
	createKeyPairSignerFromBytes,
	createSolanaRpc,
	createTransactionMessage,
	getBase64EncodedWireTransaction,
	getProgramDerivedAddress,
	pipe,
	setTransactionMessageFeePayerSigner,
	setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import {
	SOLANA_ATTESTATION_SERVICE_PROGRAM_ADDRESS,
	deriveAttestationPda,
	deriveCredentialPda,
	deriveSchemaPda,
	fetchMaybeAttestation,
	fetchMaybeCredential,
	fetchMaybeSchema,
	fetchSchema,
	getCreateAttestationInstruction,
	getCreateCredentialInstruction,
	getCreateSchemaInstruction,
	serializeAttestationData,
} from "sas-lib";

const DEFAULT_RPC_URL =
	"https://solana-devnet.g.alchemy.com/v2/RRPxZ9enn2QeJ47Hzs89nngHgfXTYGC0";
const DEFAULT_KEYPAIR_PATH = path.resolve(__dirname, "../../../keypair.json");
const DEFAULT_CREDENTIAL_NAME = "PactumKYC-Devnet";
const DEFAULT_SCHEMA_NAME = "PactumIdentityV1";
const DEFAULT_SCHEMA_VERSION = 1;
const DEFAULT_PACTUM_CORE_PROGRAM =
	"9g8fxn9YCSq4C4czHpCwn5PNpYmwEXCDN9h8qBehpQrW";

type CliOptions = {
	keypairPath: string;
	rpcUrl: string;
	nonce?: string;
	credentialName: string;
	schemaName: string;
	schemaVersion: number;
	documentId?: string;
	expiry: bigint;
	coreProgram: string;
};

function parseCliArgs(): CliOptions {
	const args = process.argv.slice(2);
	const getArg = (flag: string): string | undefined => {
		const idx = args.indexOf(flag);
		return idx !== -1 ? args[idx + 1] : undefined;
	};

	const schemaVersionRaw = getArg("--schema-version");
	const expiryRaw = getArg("--expiry");

	return {
		keypairPath: getArg("--keypair") ?? DEFAULT_KEYPAIR_PATH,
		rpcUrl: getArg("--rpc-url") ?? DEFAULT_RPC_URL,
		nonce: getArg("--nonce"),
		credentialName: getArg("--credential-name") ?? DEFAULT_CREDENTIAL_NAME,
		schemaName: getArg("--schema-name") ?? DEFAULT_SCHEMA_NAME,
		schemaVersion: schemaVersionRaw
			? Number.parseInt(schemaVersionRaw, 10)
			: DEFAULT_SCHEMA_VERSION,
		documentId: getArg("--document-id"),
		expiry: expiryRaw ? BigInt(expiryRaw) : 0n,
		coreProgram: getArg("--core-program") ?? DEFAULT_PACTUM_CORE_PROGRAM,
	};
}

async function loadKeypair(filePath: string): Promise<KeyPairSigner> {
	const resolved = path.resolve(filePath);
	const raw = fs.readFileSync(resolved, "utf-8");
	const secret = Uint8Array.from(JSON.parse(raw) as number[]);
	return createKeyPairSignerFromBytes(secret);
}

type RpcClient = ReturnType<typeof createSolanaRpc>;

async function confirmTx(rpc: RpcClient, signature: string): Promise<void> {
	assertIsSignature(signature);
	for (let i = 0; i < 30; i++) {
		const res = await rpc.getSignatureStatuses([signature]).send();
		const status = res.value[0];
		if (status) {
			if (status.err) {
				throw new Error(`Transaction failed: ${JSON.stringify(status.err)}`);
			}
			if (
				status.confirmationStatus === "confirmed" ||
				status.confirmationStatus === "finalized"
			) {
				return;
			}
		}
		await new Promise((resolve) => setTimeout(resolve, 500));
	}
	throw new Error(`Transaction ${signature} not confirmed in time`);
}

async function sendAndConfirm(
	rpc: RpcClient,
	payer: KeyPairSigner,
	instruction: Instruction,
	label: string,
): Promise<string> {
	const { value: latestBlockhash } = await rpc.getLatestBlockhash().send();

	const tx = pipe(
		createTransactionMessage({ version: 0 }),
		(m) => setTransactionMessageFeePayerSigner(payer, m),
		(m) => setTransactionMessageLifetimeUsingBlockhash(latestBlockhash, m),
		(m) => appendTransactionMessageInstructions([instruction], m),
		(m) => compileTransaction(m),
	);

	assertIsTransactionWithinSizeLimit(tx);

	const [sigDict] = await payer.signTransactions([tx]);
	const signedTx = {
		...tx,
		signatures: { ...tx.signatures, ...sigDict },
	};
	assertIsFullySignedTransaction(signedTx);
	assertIsSendableTransaction(signedTx);

	const wireTx = getBase64EncodedWireTransaction(signedTx);
	const signature = await rpc
		.sendTransaction(wireTx, {
			encoding: "base64",
			maxRetries: 5n,
			preflightCommitment: "confirmed",
		})
		.send();

	await confirmTx(rpc, signature);
	console.log(`✅ ${label} confirmed: ${signature}`);
	return signature;
}

async function deriveIdentityPda(
	coreProgram: Address,
	attestationData: Uint8Array,
): Promise<Address> {
	const idHash = crypto.createHash("sha256").update(attestationData).digest();
	const [identityPda] = await getProgramDerivedAddress({
		programAddress: coreProgram,
		seeds: [new TextEncoder().encode("identity"), idHash],
	});
	return identityPda;
}

async function main() {
	const opts = parseCliArgs();
	const signer = await loadKeypair(opts.keypairPath);
	const rpc = createSolanaRpc(opts.rpcUrl);
	const nonceAddress = address(opts.nonce ?? signer.address);

	console.log("Authority / Signer:", signer.address);
	console.log("Target Nonce (Wallet):", nonceAddress);
	console.log("SAS Program:", SOLANA_ATTESTATION_SERVICE_PROGRAM_ADDRESS);

	// 1. Credential
	const [credentialPda] = await deriveCredentialPda({
		authority: signer.address,
		name: opts.credentialName,
	});
	const existingCredential = await fetchMaybeCredential(rpc, credentialPda);
	if (existingCredential.exists) {
		console.log(`ℹ️  Credential already exists: ${credentialPda}`);
	} else {
		const ix = getCreateCredentialInstruction({
			payer: signer,
			credential: credentialPda,
			authority: signer,
			name: opts.credentialName,
			signers: [signer.address],
		});
		await sendAndConfirm(rpc, signer, ix, `CreateCredential (${credentialPda})`);
	}

	// 2. Schema (documentId: String[12], kycLevel: u8[0], verified: bool[10])
	const [schemaPda] = await deriveSchemaPda({
		credential: credentialPda,
		name: opts.schemaName,
		version: opts.schemaVersion,
	});
	const existingSchema = await fetchMaybeSchema(rpc, schemaPda);
	if (existingSchema.exists) {
		console.log(`ℹ️  Schema already exists: ${schemaPda}`);
	} else {
		const ix = getCreateSchemaInstruction({
			payer: signer,
			authority: signer,
			credential: credentialPda,
			schema: schemaPda,
			name: opts.schemaName,
			description: "Mock KYC identity schema for Pactum devnet testing",
			layout: new Uint8Array([12, 0, 10]),
			fieldNames: ["documentId", "kycLevel", "verified"],
		});
		await sendAndConfirm(rpc, signer, ix, `CreateSchema (${schemaPda})`);
	}

	const schemaAccount = await fetchSchema(rpc, schemaPda);

	// 3. Attestation
	const [attestationPda] = await deriveAttestationPda({
		credential: credentialPda,
		schema: schemaPda,
		nonce: nonceAddress,
	});
	const documentId = opts.documentId ?? `mock-kyc-${nonceAddress}`;
	const payload = {
		documentId,
		kycLevel: 1,
		verified: true,
	};
	const serializedData = serializeAttestationData(schemaAccount.data, payload);

	const existingAttestation = await fetchMaybeAttestation(rpc, attestationPda);
	if (existingAttestation.exists) {
		console.log(`ℹ️  Attestation already exists: ${attestationPda}`);
	} else {
		const ix = getCreateAttestationInstruction({
			payer: signer,
			authority: signer,
			credential: credentialPda,
			schema: schemaPda,
			attestation: attestationPda,
			nonce: nonceAddress,
			data: serializedData,
			expiry: opts.expiry,
		});
		await sendAndConfirm(
			rpc,
			signer,
			ix,
			`CreateAttestation (${attestationPda})`,
		);
	}

	const finalAttestation = await fetchMaybeAttestation(rpc, attestationPda);
	const onChainData = finalAttestation.exists
		? new Uint8Array(finalAttestation.data.data)
		: serializedData;
	const identityPda = await deriveIdentityPda(
		address(opts.coreProgram),
		onChainData,
	);

	console.log("\n=== Devnet SAS Summary ===");
	console.log(`SAS_PROGRAM_ID=${SOLANA_ATTESTATION_SERVICE_PROGRAM_ADDRESS}`);
	console.log(`SAS_CREDENTIAL_PDA=${credentialPda}`);
	console.log(`SAS_SCHEMA_PDA=${schemaPda}`);
	console.log(`SAS_ATTESTATION_PDA=${attestationPda}`);
	console.log(`NONCE_WALLET=${nonceAddress}`);
	console.log(`DOCUMENT_ID=${documentId}`);
	console.log(`ATTESTATION_DATA_HEX=${Buffer.from(onChainData).toString("hex")}`);
	console.log(`PACTUM_IDENTITY_PDA=${identityPda}`);
}

main().catch((err) => {
	console.error("Failed to provision SAS attestation:", err);
	process.exit(1);
});
