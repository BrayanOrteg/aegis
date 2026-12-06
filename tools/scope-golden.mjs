// Regenerates tests/fixtures/scope/frames.json from the vendored original
// (vendor/phosphor-scope): the oracle for src/scope/original.rs.
//   node tools/scope-golden.mjs
import { writeFileSync } from "node:fs";
import { frame } from "../vendor/phosphor-scope/scope-frame.mjs";

const TS = [0, 0.04, 1.3, 6.97, 7.05, 13.37, 20.1, 34.9];
const out = TS.map((t) => ({ t, ...frame(t) }));
writeFileSync(new URL("../tests/fixtures/scope/frames.json", import.meta.url), JSON.stringify(out, null, 1) + "\n");
console.log(`wrote ${out.length} frames`);
