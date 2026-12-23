import { execSync } from "child_process";
import { readFileSync } from "fs";
import toml from "toml";

import packageJson from "../package.json";

let dependencies = {
  ...packageJson.dependencies,
  ...packageJson.devDependencies,
};
let toUpdate: string[] = [];

for (let key in dependencies) {
  if (key.startsWith("@tauri-apps/")) {
    toUpdate.push(key);
  }
}

// run install instead update to get the latest version.
// `@latest` forces a bump past the exact pin in package.json and `--save-exact`
// re-writes it as an exact version (no `^`), keeping tauri from ever floating.
let command = `npm install --save-exact ${toUpdate.map((p) => `${p}@latest`).join(" ")}`;
console.info(`${command}\n`);
execSync(command, { stdio: "inherit" });

const cargoToml = toml.parse(readFileSync("src/Cargo.toml", "utf-8"));
dependencies = {
  ...cargoToml["build-dependencies"],
  ...cargoToml.dependencies,
};
toUpdate = [];

for (let key in dependencies) {
  if (key.startsWith("tauri")) {
    toUpdate.push(key);
  }
}

// `--pinned` is required because the tauri crates use exact (`=x.y.z`)
// requirements in Cargo.toml, which cargo-edit skips by default.
command = `cargo upgrade --pinned -p ${toUpdate.join(" -p ")}`;
console.info(`${command}\n`);
execSync(command, { stdio: "inherit" });
