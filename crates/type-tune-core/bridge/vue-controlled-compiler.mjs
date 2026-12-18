#!/usr/bin/env node
// Type Tune-owned Vue template compiler. This script is not a project plugin and must not load
// project configuration. Options are fixed by the supported integration contract.

import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const PROTOCOL = "type-tune.vue-controlled-compiler.v1";
const ARTIFACT_SHA256 =
  "658d5b54498be5e13b6c4b59231834afe6458a52c7b64797bcaa60a85e00e4e6";
const OPTIONS = {
  mode: "function",
  delimiters: ["{{", "}}"],
  expressionPlugins: ["typescript"],
  nodeTransforms: [],
  directiveTransforms: {},
};

if (Number(process.versions.node.split(".")[0]) < 22) {
  fail("Node.js version 22 or later is required");
}

const request = JSON.parse(readFileSync(0, "utf8"));
if (request.protocol !== PROTOCOL) {
  fail("controlled compiler protocol mismatch");
}
if (!Array.isArray(request.templates)) {
  fail("controlled compiler request is missing templates");
}

const compilerBytes = readFileSync(request.compilerPath);
const compilerSha256 = sha256(compilerBytes);
if (compilerSha256 !== ARTIFACT_SHA256) {
  fail("compiler artifact identity or version does not match the pinned profile");
}

const compiler = {};
vm.runInNewContext(compilerBytes.toString("utf8"), compiler, { timeout: 1000 });
if (typeof compiler.VueCompilerDOM?.compile !== "function") {
  fail("pinned compiler artifact does not export VueCompilerDOM.compile");
}

const results = [];
for (const entry of request.templates) {
  if (typeof entry?.path !== "string" || typeof entry?.source !== "string") {
    fail("controlled compiler template entries must include path and source");
  }
  let compiled;
  try {
    compiled = compiler.VueCompilerDOM.compile(entry.source, {
      mode: OPTIONS.mode,
      delimiters: OPTIONS.delimiters,
      expressionPlugins: OPTIONS.expressionPlugins,
      nodeTransforms: OPTIONS.nodeTransforms,
      directiveTransforms: OPTIONS.directiveTransforms,
    });
  } catch (error) {
    fail(`controlled compiler failed to compile ${entry.path}: ${error}`);
  }
  if (compiled?.errors?.length) {
    fail(`controlled compiler reported errors for ${entry.path}`);
  }
  if (typeof compiled?.code !== "string") {
    fail(`controlled compiler returned no code for ${entry.path}`);
  }
  results.push({
    path: entry.path,
    templateSha256: sha256(entry.source),
    outputSha256: sha256(compiled.code),
  });
}

process.stdout.write(
  `${JSON.stringify({
    protocol: PROTOCOL,
    compilerSha256,
    options: OPTIONS,
    results,
  })}\n`,
);

function sha256(value) {
  return createHash("sha256").update(value).digest("hex");
}

function fail(message) {
  process.stderr.write(`${message}\n`);
  process.exit(1);
}
