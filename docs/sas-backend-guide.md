# SAS Fake Attestation & Backend Integration Guide (Devnet)

This guide explains how to generate mock/fake **Solana Attestation Service (SAS)** attestations on Solana Devnet and how to integrate them in the backend and client flows for `pactum-core`.

---

## 1. Devnet Provisioned Accounts

The official SAS program on Solana Devnet is deployed and active. A devnet Credential and Schema controlled by `keypair.json` (`HDAdwQWfT98S4JhyZ6dngceCsvNf9ndnFiuq8AAqhL5X`) have already been provisioned:

| Resource | Address |
| :--- | :--- |
| **SAS Program ID** | `22zoJMtdu4tQc2PzL74ZUT7FrwgB1Udec8DdW4yw4BdG` |
| **Issuer / Signer Authority** | `HDAdwQWfT98S4JhyZ6dngceCsvNf9ndnFiuq8AAqhL5X` |
| **Credential PDA (`PactumKYC-Devnet`)** | `FJun3PokfoqR3a2UppkPL4SoeYrXk5PgF12fDmn8iM8P` |
| **Schema PDA (`PactumIdentityV1`, v1)** | `FcGCaqkRZebfvogMB5w4x7oFYLmTLJQQ1vEomVxkPSLw` |
| **Sample Attestation PDA (for `HDAd...hL5X`)** | `2c21HnjmLWya7FKtPF5YCvyVvzZKUqzjfXDoZ23X9XF2` |
| **Sample `Identity` PDA (`pactum-core`)** | `64Xx4oCeDopTEgMy66tFZP6dczZXXGMNcrqWxWfMTtxU` |

### Recommended Backend Environment Variables

```env
SOLANA_RPC_URL=https://api.devnet.solana.com
SAS_PROGRAM_ID=22zoJMtdu4tQc2PzL74ZUT7FrwgB1Udec8DdW4yw4BdG
SAS_CREDENTIAL_PDA=FJun3PokfoqR3a2UppkPL4SoeYrXk5PgF12fDmn8iM8P
SAS_SCHEMA_PDA=FcGCaqkRZebfvogMB5w4x7oFYLmTLJQQ1vEomVxkPSLw
# JSON array or secret key for HDAdwQWfT98S4JhyZ6dngceCsvNf9ndnFiuq8AAqhL5X
SAS_ISSUER_KEYPAIR_PATH=./keypair.json
```

---

## 2. How `pactum-core` Validates the Attestation

Before calling `link_sas_identity` (or any KYC/KYB-gated instruction), `verify_sas_attestation` and `verify_and_anchor_identity` (`programs/pactum-core/src/state/sas.rs`) enforce:

1. `sas_attestation.owner == global_config.sas_program` and `sas_credential.owner == global_config.sas_program`.
2. `sas_credential == global_config.sas_credential` (or `marketplace.kyb_credential` when applicable).
3. `attestation.nonce == user_authority` (the attestation's `nonce` **must** equal the user's wallet public key).
4. `attestation.expiry == 0 || attestation.expiry >= now`.
5. `credential.authorized_signers.contains(&attestation.signer)`.
6. `!attestation.data.is_empty()` and `Identity` PDA = `["identity", sha256(attestation.data)]` on `pactum-core` (anti-Sybil: each unique `attestation.data` can only be claimed by one wallet).

---

## 3. CLI Usage (Manual Testing)

You can issue a fake attestation for any test wallet from this repository using `tools/sas-attestation`:

```bash
pnpm --filter sas-attestation start -- \
  --keypair ../../keypair.json \
  --nonce <USER_WALLET_PUBKEY> \
  --document-id "mock-kyc-user-123"
```

The script is idempotent: if the Credential or Schema already exists, it skips creation and only creates the Attestation for the target `--nonce`.

---

## 4. Backend Integration (`sas-lib` + `@solana/kit`)

Install dependencies in your backend service:

```bash
pnpm add sas-lib @solana/kit@^5.0.0
```

> **Note:** `sas-lib@1.0.10` targets `@solana/kit@^5.0.0`. Keep `@solana/kit` aligned with `^5.0.0` in the service/module that calls `sas-lib` to avoid duplicate RPC type mismatches.

### Step A: Issue an Attestation for a User Wallet

When a user completes your mock/devnet KYC endpoint, the backend signs and submits a `CreateAttestation` transaction using the issuer keypair (`HDAdwQWfT98S4JhyZ6dngceCsvNf9ndnFiuq8AAqhL5X`):

```ts
import crypto from "crypto";
import {
	address,
	appendTransactionMessageInstructions,
	assertIsFullySignedTransaction,
	assertIsSendableTransaction,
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
	deriveAttestationPda,
	fetchMaybeAttestation,
	fetchSchema,
	getCreateAttestationInstruction,
	serializeAttestationData,
} from "sas-lib";

export async function issueDevnetFakeAttestation(params: {
	rpcUrl: string;
	issuerSecretBytes: Uint8Array;
	credentialPda: string;
	schemaPda: string;
	userWallet: string;
	documentId: string; // MUST be unique per real user (anti-Sybil sha256)
	pactumCoreProgramId: string;
}) {
	const rpc = createSolanaRpc(params.rpcUrl);
	const issuer = await createKeyPairSignerFromBytes(params.issuerSecretBytes);
	const credential = address(params.credentialPda);
	const schema = address(params.schemaPda);
	const nonce = address(params.userWallet);

	const [attestationPda] = await deriveAttestationPda({
		credential,
		schema,
		nonce,
	});

	const existing = await fetchMaybeAttestation(rpc, attestationPda);
	let attestationData: Uint8Array;

	if (existing.exists) {
		attestationData = new Uint8Array(existing.data.data);
	} else {
		const schemaAcc = await fetchSchema(rpc, schema);
		attestationData = serializeAttestationData(schemaAcc.data, {
			documentId: params.documentId,
			kycLevel: 1,
			verified: true,
		});

		const ix = getCreateAttestationInstruction({
			payer: issuer,
			authority: issuer,
			credential,
			schema,
			attestation: attestationPda,
			nonce,
			data: attestationData,
			expiry: 0n,
		});

		const { value: latestBlockhash } = await rpc.getLatestBlockhash().send();
		const tx = pipe(
			createTransactionMessage({ version: 0 }),
			(m) => setTransactionMessageFeePayerSigner(issuer, m),
			(m) => setTransactionMessageLifetimeUsingBlockhash(latestBlockhash, m),
			(m) => appendTransactionMessageInstructions([ix], m),
			(m) => compileTransaction(m),
		);

		const [sigs] = await issuer.signTransactions([tx]);
		const signedTx = { ...tx, signatures: { ...tx.signatures, ...sigs } };
		assertIsFullySignedTransaction(signedTx);
		assertIsSendableTransaction(signedTx);

		await rpc
			.sendTransaction(getBase64EncodedWireTransaction(signedTx), {
				encoding: "base64",
				preflightCommitment: "confirmed",
			})
			.send();
	}

	const idHash = crypto.createHash("sha256").update(attestationData).digest();
	const [identityPda] = await getProgramDerivedAddress({
		programAddress: address(params.pactumCoreProgramId),
		seeds: [new TextEncoder().encode("identity"), idHash],
	});

	return {
		attestationPda,
		credentialPda: credential,
		identityPda,
		idHashHex: idHash.toString("hex"),
	};
}
```

### Step B: Link the Attestation in `pactum-core`

After the attestation exists on-chain (and the user has created their `UserMainAcc` via `init_user_main`), the client/backend builds `link_sas_identity` using `@GestLabs2-0/pactum-core` and has the user wallet sign `authority`:

```ts
import { getLinkSasIdentityInstructionAsync } from "@GestLabs2-0/pactum-core";
import { address, type TransactionSigner } from "@solana/kit";

const linkIx = await getLinkSasIdentityInstructionAsync({
	identity: address(identityPda),
	authority: userSigner, // TransactionSigner for userWallet
	payer: userSigner,     // or backend fee-payer signer
	sasAttestation: address(attestationPda),
	sasCredential: address(process.env.SAS_CREDENTIAL_PDA!),
});
```

---

## 5. Configuring `GlobalConfig` When Redeploying Contracts

When initializing `pactum-config` on your new devnet deployment, pass the SAS Program ID and Credential PDA so `GlobalConfig` trusts this credential:

```bash
pnpm --filter initialize-contracts start -- \
  --program config \
  --keypair ../../keypair.json \
  --mint-address <USDC_MINT> \
  --sas-program 22zoJMtdu4tQc2PzL74ZUT7FrwgB1Udec8DdW4yw4BdG \
  --sas-credential FJun3PokfoqR3a2UppkPL4SoeYrXk5PgF12fDmn8iM8P
```

If `GlobalConfig` is already initialized on the new deployment, call `update_config` with `sasProgram` and `sasCredential` set to those same addresses.
