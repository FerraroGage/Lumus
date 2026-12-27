import { readFileSync } from "node:fs";

/** The version in Cargo.toml. */
export const version = /^version = "([^"]+)"/m.exec(readFileSync(new URL("../Cargo.toml", import.meta.url), "utf8"))![1];
