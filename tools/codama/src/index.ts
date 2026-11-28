import type { AnchorIdl } from "@codama/nodes-from-anchor";

import { rootNodeFromAnchor } from "@codama/nodes-from-anchor";
import { renderVisitor } from "@codama/renderers-js";
import { createFromRoot } from "codama";
import { promises as fs } from "fs";
import path from "path";

const dirname = import.meta.dirname;

const loadAnchorIDLs = async () => {
	const basePath = path.join(dirname, "../../../target/idl");
	const dirPath = path.join(basePath);

	try {
		const files = await fs.readdir(dirPath);
		const jsonFiles = files.filter((file) => file.endsWith(".json"));

		const filePaths = jsonFiles.map((file) => path.join(dirPath, file));
		const fileContents = await Promise.all(
			filePaths.map((filePath) => fs.readFile(filePath, "utf-8"))
		);
		return fileContents.map((content) => JSON.parse(content) as AnchorIdl);
	} catch (err) {
		if (err instanceof Error && "code" in err && err.code === "ENOENT") {
			throw new Error(`Failed to load IDL: ${dirPath} does not exist`);
		}
		throw err;
	}
};

async function main() {
	const idls = await loadAnchorIDLs();

	const programs = idls.map((idl) => {
		let name = "UnknownProgram";
		if ("metadata" in idl && idl.metadata && "name" in idl.metadata) {
			name = idl.metadata.name;
		}

		return {
			codama: createFromRoot(rootNodeFromAnchor(idl)),
			name: name,
		};
	});

	await Promise.all(
		programs.map(async (program) => {
			const generatedPath = path.join(
				dirname,
				"../../../packages",
				program.name.toLowerCase()
			);
			await program.codama
				.accept(
					renderVisitor(generatedPath, {
						syncPackageJson: true,
						generatedFolder: "src/",
					})
				)
				.then(() => {
					console.log(generatedPath, ": Done");
				})
				.catch((err: unknown) => {
					console.log(err);
				});

			// Codama's generated plugin wrapper annotates `Omit<T, ...> & { ... }`,
			// which fails TS2322 against `extendClient`'s `Simplify<...>` return type.
			const programsDir = path.join(generatedPath, "src/programs");
			const programFiles = await fs.readdir(programsDir);
			await Promise.all(
				programFiles
					.filter((file) => file.endsWith(".ts") && file !== "index.ts")
					.map(async (file) => {
						const filePath = path.join(programsDir, file);
						const content = await fs.readFile(filePath, "utf-8");
						const updated = content.replace(
							/(\(\s*client:\s*T,?\s*\)):\s*Omit<T,\s*"[^"]+">\s*&\s*\{\s*[^}]+\s*\}\s*=>/g,
							"$1 =>"
						);
						if (updated !== content) {
							await fs.writeFile(filePath, updated, "utf-8");
						}
					})
			);

			const packageJsonPath = path.join(generatedPath, "package.json");

			const packageFileRead = await fs
				.readFile(packageJsonPath, "utf-8")
				.then((val) => val)
				.catch((error) => console.log(error));

			const pkg = JSON.parse(packageFileRead as string);

			pkg.name = `@GestLabs2-0/${program.name
				.toLowerCase()
				.replace(/_/g, "-")}`;
			pkg.version = "1.0.0";

			await fs.writeFile(packageJsonPath, JSON.stringify(pkg, null, 2));
		})
	);
}

await main();
