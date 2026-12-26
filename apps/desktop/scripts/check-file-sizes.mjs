import { globSync, statSync } from "node:fs";
import process from "node:process";

const LIMIT = 20_000;
const paths = globSync("{src,src-tauri/src,src-tauri/tests}/**/*.{ts,rs,css}");
const offenders = paths
    .map((path) => ({ path, size: statSync(path).size }))
    .filter(({ size }) => size > LIMIT);
const report = offenders.map(({ path, size }) => `${path}: ${size} bytes (limit ${LIMIT})\n`);
if (offenders.length) report.push("Split it by responsibility.\n");
if (!paths.length) report.push("No file found: run from apps/desktop.\n");

process.stderr.write(report.join(""));
process.exitCode = report.length ? 1 : 0;
