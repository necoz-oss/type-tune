import fs from "node:fs";
import path from "node:path";
import { createHash } from "node:crypto";
import { createRequire } from "node:module";
import { performance } from "node:perf_hooks";

const protocol = "type-tune.compiler-resolution.v2";
const started = performance.now();
const declaration = /\.d\.(?:ts|mts|cts)$/;
const implementation = /\.(?:ts|tsx)$/;
const blocked = new Set(["node_modules", ".git", "bower_components", "jspm_packages"]);
const require = createRequire(import.meta.url);
const windows = process.platform === "win32";
const absolute = (name) => path.resolve(windows ? name.replace(/^\\\\\?\\([A-Za-z]:)/, "$1").replace(/^\\\\\?\\UNC\\/, "\\\\") : name);
const key = (name) => windows ? name.toLowerCase() : name;
const digest = (text) => createHash("sha256").update(text).digest("hex");
const elapsed = (since) => Math.round(performance.now() - since);
const compareText = (a, b) => a < b ? -1 : a > b ? 1 : 0;

function run(request) {
  if (request.protocol !== protocol) throw Error("Unsupported bridge request protocol.");
  const root = absolute(request.root);
  const ts = require(absolute(request.compiler));
  if (!/^(4\.9|5\.[58]|6\.0)\.\d+$/.test(ts.version)) {
    throw Error(`Unsupported TypeScript ${ts.version}. Install TypeScript 4.9, 5.5, 5.8, or 6.0.`);
  }
  const startup = Math.round(started);
  const compilerLoad = elapsed(started);
  let denied;
  const identities = new Map();
  const inputs = new Map();
  const loaded = new Map();

  function refuse(message) {
    denied ??= message;
    throw Error(denied);
  }

  function contentsIdentity(name) {
    if (/[\u0000-\u001f?#]/.test(name) || name.startsWith("virtual:")) {
      refuse(`Unsupported source identity ${JSON.stringify(name)}.`);
    }
    const logical = absolute(name);
    if (identities.has(logical)) return identities.get(logical);
    let canonical;
    try {
      canonical = absolute(fs.realpathSync.native(logical));
    } catch (error) {
      if (error.code === "ENOENT" || error.code === "ENOTDIR") return undefined;
      refuse(`Cannot resolve source identity ${logical}: ${error.message}`);
    }
    if (!fs.statSync(canonical).isFile()) refuse(`Unsupported non-file source ${logical}.`);
    let role;
    if (declaration.test(logical) && declaration.test(canonical)) {
      role = "declaration";
    } else if (logical.endsWith(".json") && canonical.endsWith(".json")) {
      role = "metadata";
    } else {
      const relative = path.relative(root, logical);
      const parts = relative.split(path.sep);
      if (relative === ".." || relative.startsWith(`..${path.sep}`) ||
          path.isAbsolute(relative) || logical.split(path.sep).some((part) => blocked.has(part.toLowerCase()))) {
        refuse(`Unauthorized implementation source ${logical} (resolved to ${canonical}) before reading it.`);
      }
      if (relative.includes(":") || (!windows && relative.includes("\\")) ||
          !implementation.test(logical) || declaration.test(logical)) {
        refuse(`Unsupported implementation source ${logical} before reading it.`);
      }
      if (!request.includeGenerated && (parts.some((part) => part === "generated" || part === "__generated__") ||
          /\.generated\.tsx?$/.test(logical))) {
        refuse(`Generated implementation source ${logical} requires --include-generated.`);
      }
      if (logical !== canonical) {
        refuse(`Unsupported implementation symlink or alias ${logical} (resolved to ${canonical}) before reading it.`);
      }
      role = "implementation";
    }
    const identity = { logical, canonical, role };
    if (identities.size >= request.maxSources * 2) refuse("Compiler input identity limit exceeded.");
    identities.set(logical, identity);
    return identity;
  }

  // Capture the compiler's BOM-aware reader. Every path to source text goes through readFile.
  const readText = ts.sys.readFile.bind(ts.sys);
  function readFile(fileName) {
    const identity = contentsIdentity(fileName);
    if (!identity) return undefined;
    const source = readText(identity.canonical);
    if (source !== undefined) {
      const hash = digest(source);
      if (inputs.has(identity.logical) && inputs.get(identity.logical) !== hash) {
        refuse(`Compiler input changed during resolution: ${identity.logical}.`);
      }
      inputs.set(identity.logical, hash);
    }
    return source;
  }
  ts.sys.readFile = readFile;
  const realpath = ts.sys.realpath.bind(ts.sys);
  function guardedRealpath(fileName) {
    const target = realpath(fileName);
    // TypeScript canonicalizes package directories when reading peer metadata.
    // File aliases still pass through the same identity checks as source reads.
    if (key(absolute(fileName)) !== key(absolute(target)) && !fs.statSync(target).isDirectory()) {
      contentsIdentity(fileName);
    }
    return target;
  }
  const project = absolute(request.project);
  function readConfig(fileName) {
    const source = readFile(fileName);
    if (source !== undefined && ts.parseConfigFileTextToJson(fileName, source).config?.vueCompilerOptions !== undefined) {
      refuse(`Vue compiler configuration is unsupported: ${fileName}.`);
    }
    return source;
  }
  const configHost = {
    ...ts.sys,
    readFile: readConfig,
    realpath: guardedRealpath,
    onUnRecoverableConfigFileDiagnostic: (diagnostic) => checkDiagnostics([diagnostic]),
  };
  const parsed = ts.getParsedCommandLineOfConfigFile(project, {}, configHost);
  if (denied) throw Error(denied);
  if (!parsed) throw Error("TypeScript configuration could not be parsed.");
  checkDiagnostics(parsed.errors);
  const options = parsed.options;
  const mode = ts.getEmitModuleResolutionKind(options);
  if (![1, 2, 3, 99, 100].includes(mode) || (mode === 100 && ts.version.startsWith("4."))) {
    throw Error(`Unsupported TypeScript module resolution mode ${mode}.`);
  }
  if (parsed.projectReferences?.length || options.plugins?.length || options.allowJs ||
      options.checkJs || options.resolveJsonModule || options.allowArbitraryExtensions ||
      options.preserveSymlinks || options.noResolve || options.jsxImportSource ||
      options.noLib && options.lib?.length) {
    throw Error("Compiler resolution bridge cannot verify this configuration (project references, plugins, or unsupported source options).");
  }
  const rootNames = parsed.fileNames.filter((name) => {
    if (request.includeGenerated) return true;
    const relative = path.relative(root, absolute(name));
    return !relative.split(path.sep).some((part) => part === "generated" || part === "__generated__") &&
      !/\.generated\.tsx?$/.test(name);
  });
  if (rootNames.length > request.maxSources) throw Error("Compiler root limit exceeded.");
  const config = elapsed(started) - compilerLoad;
  const programStarted = performance.now();
  const host = ts.createCompilerHost(options, true);
  Object.assign(host, {
    readFile,
    realpath: guardedRealpath,
    getCurrentDirectory: () => root,
    getSourceFile(fileName, target) {
      const identity = contentsIdentity(fileName);
      if (!identity) return undefined;
      if (identity.role === "metadata") refuse(`Unsupported program source ${fileName}.`);
      const source = readFile(fileName);
      if (source === undefined) refuse(`Could not read program source ${fileName}.`);
      loaded.set(identity.logical, identity);
      if (loaded.size > request.maxSources) refuse("Compiler program source limit exceeded.");
      return ts.createSourceFile(fileName, source, target, true);
    },
    writeFile() {
      refuse("Writing compiler output is disabled.");
    },
  });
  const program = ts.createProgram({ rootNames, options, host });
  if (denied) throw Error(denied);
  // Check that the selected compiler accepts the full combination of options.
  checkDiagnostics(program.getOptionsDiagnostics());
  checkDiagnostics(program.getGlobalDiagnostics());
  checkDiagnostics(program.getSyntacticDiagnostics());
  const programMs = elapsed(programStarted);
  const graphStarted = performance.now();
  const sources = [];
  const edges = [];
  const members = new Set();
  for (const file of program.getSourceFiles()) {
    const identity = loaded.get(absolute(file.fileName));
    if (!identity || file.isDeclarationFile !== (identity.role === "declaration")) {
      throw Error(`Compiler returned an unsupported source identity ${file.fileName}.`);
    }
    members.add(identity.logical);
    sources.push({ ...identity, hash: inputs.get(identity.logical), outgoing: 0 });
  }
  if (members.size !== loaded.size || sources.length !== members.size ||
      rootNames.some((name) => !members.has(absolute(name)))) {
    throw Error("Compiler program membership is incomplete or ambiguous.");
  }
  if (typeof program.getResolvedModuleFromModuleSpecifier !== "function" &&
      !(ts.version.startsWith("4.9.") && typeof ts.getResolvedModule === "function" &&
        typeof ts.getModeForUsageLocation === "function")) {
    throw Error("Compiler does not provide program module resolution evidence.");
  }

  function edge(file, specifier, kind, target, originalPath) {
    if (originalPath) contentsIdentity(originalPath);
    const identity = target && contentsIdentity(target);
    if (!identity || !members.has(identity.logical)) {
      throw Error(`Incomplete compiler graph in ${file.fileName}: ${JSON.stringify(specifier)} has no resolved program member.`);
    }
    if (edges.length >= request.maxEdges) throw Error("Compiler graph edge limit exceeded.");
    edges.push({ from: absolute(file.fileName), specifier, kind, to: identity.logical });
  }

  for (const [index, file] of program.getSourceFiles().entries()) {
    const firstEdge = edges.length;
    // Program imports include compiler-generated imports. Use each occurrence's cached
    // resolution, preserving import/require conditions and import attributes.
    for (const literal of [...file.imports ?? [], ...file.moduleAugmentations ?? []]) {
      if (!ts.isStringLiteralLike(literal)) continue; // Global augmentations have no module target.
      const parent = literal.parent;
      let kind = "unsupported";
      if (parent && ts.isImportDeclaration(parent)) kind = "import";
      if (parent && ts.isExportDeclaration(parent)) kind = "export";
      if (parent && ts.isLiteralTypeNode(parent) && parent.parent && ts.isImportTypeNode(parent.parent)) kind = "import-type";
      const result = program.getResolvedModuleFromModuleSpecifier
        ? program.getResolvedModuleFromModuleSpecifier(literal, file)?.resolvedModule
        : ts.getResolvedModule(file, literal.text, ts.getModeForUsageLocation(file, literal));
      edge(file, literal.text, kind, result?.resolvedFileName, result?.originalPath);
    }
    for (const reference of file.referencedFiles) {
      edge(file, reference.fileName, "reference", ts.resolveTripleslashReference(reference.fileName, file.fileName));
    }
    for (const reference of file.typeReferenceDirectives) {
      const result = program.getResolvedTypeReferenceDirectiveFromTypeReferenceDirective
        ? program.getResolvedTypeReferenceDirectiveFromTypeReferenceDirective(reference, file)?.resolvedTypeReferenceDirective
        : file.resolvedTypeReferenceDirectiveNames?.get(reference.fileName.toLowerCase(), reference.resolutionMode || file.impliedNodeFormat);
      edge(file, reference.fileName, "type-reference", result?.resolvedFileName, result?.originalPath);
    }
    if (!options.noLib) {
      for (const reference of file.libReferenceDirectives) {
        edge(file, reference.fileName, "lib-reference", program.getLibFileFromReference(reference)?.fileName);
      }
    }
    if (!file.isDeclarationFile) checkRuntimeImports(file);
    sources[index].outgoing = edges.length - firstEdge;
  }
  const graph = elapsed(graphStarted);
  if (request.validate) checkDiagnostics(ts.getPreEmitDiagnostics(program));
  if (denied) throw Error(denied);
  const duplicateStarted = performance.now();
  const duplicateGroups = request.includeDuplicates
    ? structuralDuplicateGroups(ts, program, root, readFile, loaded)
    : [];
  const duplicateAnalysis = request.includeDuplicates ? elapsed(duplicateStarted) : 0;
  return {
    protocol, status: "complete", compilerVersion: ts.version, mode, sources, edges,
    metadata: [...inputs].filter(([name]) => identities.get(name).role === "metadata"), duplicateGroups,
    timings: { startup, compilerLoad, config, program: programMs, graph, duplicateAnalysis },
    peakRssKiB: process.resourceUsage().maxRSS,
  };

  function checkRuntimeImports(file) {
    function visit(node) {
      if (ts.isCallExpression(node)) {
        const expression = node.expression;
        if ((ts.isIdentifier(expression) && expression.text === "require") ||
            (ts.isPropertyAccessExpression(expression) && expression.name.text === "require") ||
            expression.kind === ts.SyntaxKind.ImportKeyword) {
          throw Error(`Unsupported runtime import in ${file.fileName}.`);
        }
      }
      ts.forEachChild(node, visit);
    }
    visit(file);
  }

  function checkDiagnostics(diagnostics) {
    const errors = diagnostics.filter((diagnostic) => diagnostic.category === ts.DiagnosticCategory.Error);
    if (errors.length) {
      throw Error(errors.slice(0, 10).map((diagnostic) =>
        `TS${diagnostic.code}: ${ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")}`).join("\n"));
    }
  }
}

function structuralDuplicateGroups(ts, program, root, readProjectText, loaded) {
  const checker = program.getTypeChecker();
  const options = program.getCompilerOptions();
  const buckets = new Map();
  const packageCache = new Map();
  const loadedByKey = new Map([...loaded].map(([name, identity]) => [key(name), identity]));
  let exportedTypeCount = 0;
  for (const source of program.getSourceFiles()) {
    const identity = loadedSource(source.fileName);
    if (source.isDeclarationFile || !identity || identity.role !== "implementation") continue;
    for (const node of source.statements) {
      if ((!ts.isTypeAliasDeclaration(node) && !ts.isInterfaceDeclaration(node)) ||
          !node.modifiers?.some((modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword) ||
          node.modifiers?.some((modifier) => modifier.kind === ts.SyntaxKind.DefaultKeyword) ||
          node.typeParameters?.length) continue;
      exportedTypeCount += 1;
      if (exportedTypeCount > 10_000) throw Error("Structural duplicate declaration limit exceeded.");
      const type = checker.getTypeAtLocation(node.name);
      if (!(type.flags & ts.TypeFlags.Object)) continue;
      const shape = objectShape(ts, checker, type, new Set(), options);
      if (!shape) continue;
      const sourcePath = path.relative(root, identity.logical).split(path.sep).join('/');
      const start = node.getStart(source);
      const position = source.getLineAndCharacterOfPosition(start);
      const declaration = {
        name: node.name.text,
        kind: ts.isTypeAliasDeclaration(node) ? "typeAlias" : "interface",
        sourcePath,
        line: position.line + 1,
        column: position.character + 1,
        packageName: packageName(identity.logical),
      };
      const entry = buckets.get(shape.key) ?? { shape: shape.json, declarations: [] };
      entry.declarations.push(declaration);
      buckets.set(shape.key, entry);
    }
  }
  function packageName(fileName) {
    let directory = path.dirname(fileName);
    const visited = [];
    while (isWithinRoot(directory)) {
      const directoryKey = key(absolute(directory));
      if (packageCache.has(directoryKey)) return packageCache.get(directoryKey);
      visited.push(directory);
      const manifest = path.join(directory, "package.json");
      try {
        let text;
        try {
          const canonical = absolute(fs.realpathSync.native(manifest));
          if (!isWithinRoot(canonical) || key(canonical) !== key(absolute(manifest))) {
            text = undefined;
          } else {
            text = readProjectText(manifest);
          }
        } catch (error) {
          if (error.code === "ENOENT" || error.code === "ENOTDIR") text = undefined;
          else throw error;
        }
        if (text !== undefined) {
          const name = JSON.parse(text).name ?? null;
          for (const visitedDirectory of visited) {
            packageCache.set(key(absolute(visitedDirectory)), name);
          }
          return name;
        }
      } catch (error) {
        throw Error(`Cannot inspect package boundary ${manifest}: ${error.message}`);
      }
      if (key(absolute(directory)) === key(root)) break;
      directory = path.dirname(directory);
    }
    for (const visitedDirectory of visited) packageCache.set(key(absolute(visitedDirectory)), null);
    return null;
  }
  function loadedSource(fileName) {
    const logical = absolute(fileName);
    const identity = loaded.get(logical) ?? loadedByKey.get(key(logical));
    if (!identity || !isWithinRoot(identity.logical)) return undefined;
    return identity;
  }
  function isWithinRoot(fileName) {
    const relative = path.relative(root, absolute(fileName));
    if (relative === "") return true;
    if (path.isAbsolute(relative)) return false;
    const first = relative.split(path.sep)[0];
    return first !== "..";
  }
  return [...buckets.entries()]
    .filter(([, value]) => value.declarations.length > 1)
    .map(([key, value]) => ({
      fingerprint: digest(key),
      matchingEvidence: "exact compiler-resolved object property shape; names and declaration order ignored",
      propertyCount: value.shape.length,
      declarations: value.declarations.sort((a, b) =>
        compareText(a.sourcePath, b.sourcePath) || a.line - b.line ||
        a.column - b.column || compareText(a.name, b.name)),
    }))
    .sort((a, b) => compareText(a.fingerprint, b.fingerprint));
}

function objectShape(ts, checker, type, active, options) {
  if (active.size > 64) return undefined;
  if (type.flags & (ts.TypeFlags.Any | ts.TypeFlags.Unknown | ts.TypeFlags.TypeParameter |
      ts.TypeFlags.Never | ts.TypeFlags.Intersection)) return undefined;
  if (type.flags & ts.TypeFlags.Union) {
    const members = type.types.map((member) => objectShape(ts, checker, member, active, options));
    if (members.some((member) => !member)) return undefined;
    const keys = [...new Set(members.map((member) => member.key))].sort(compareText);
    return { key: `union:${JSON.stringify(keys)}`, json: [] };
  }
  if (type.flags & ts.TypeFlags.StringLiteral) return { key: `string:${JSON.stringify(type.value)}`, json: [] };
  if (type.flags & ts.TypeFlags.NumberLiteral) return { key: `number:${type.value}`, json: [] };
  if (type.flags & ts.TypeFlags.BooleanLiteral) return { key: `boolean:${checker.typeToString(type)}`, json: [] };
  if (type.flags & ts.TypeFlags.String) return { key: "string", json: [] };
  if (type.flags & ts.TypeFlags.Number) return { key: "number", json: [] };
  if (type.flags & ts.TypeFlags.Boolean) return { key: "boolean", json: [] };
  if (type.flags & ts.TypeFlags.BigInt) return { key: "bigint", json: [] };
  if (type.flags & ts.TypeFlags.Null) return { key: "null", json: [] };
  if (type.flags & ts.TypeFlags.Undefined) return { key: "undefined", json: [] };
  if (!(type.flags & ts.TypeFlags.Object) || active.has(type)) return undefined;
  if (type.objectFlags & ts.ObjectFlags.Mapped) return undefined;
  if ((type.objectFlags & ts.ObjectFlags.Reference) && type.target?.typeParameters?.length) return undefined;
  if (checker.getSignaturesOfType(type, ts.SignatureKind.Call).length ||
      checker.getSignaturesOfType(type, ts.SignatureKind.Construct).length ||
      checker.getIndexInfosOfType(type).length) return undefined;
  const symbols = checker.getPropertiesOfType(type);
  if (symbols.length > 10_000) return undefined;
  const next = new Set(active);
  next.add(type);
  const properties = [];
  for (const symbol of symbols) {
    const name = String(symbol.escapedName);
    if (name.startsWith("__@")) return undefined;
    const declaration = symbol.valueDeclaration ?? symbol.declarations?.[0];
    if (!declaration) return undefined;
    const modifiers = ts.getCombinedModifierFlags(declaration);
    if (modifiers & (ts.ModifierFlags.Private | ts.ModifierFlags.Protected)) return undefined;
    const readonly = (modifiers & ts.ModifierFlags.Readonly) !== 0;
    const optional = (symbol.flags & ts.SymbolFlags.Optional) !== 0;
    // The public checker API does not expose whether `undefined` on an optional property came
    // from its source annotation or optional-property read semantics. Fail closed when TS gives
    // those forms distinct write semantics.
    if (optional && options.exactOptionalPropertyTypes) return undefined;
    const propertyType = checker.getTypeOfSymbolAtLocation(symbol, declaration);
    const nested = objectShape(ts, checker, propertyType, next, options);
    if (!nested) return undefined;
    properties.push({ name, optional, readonly, type: nested.key });
  }
  properties.sort((a, b) => compareText(a.name, b.name));
  return { key: `object:${JSON.stringify(properties)}`, json: properties };
}

try {
  const request = JSON.parse(fs.readFileSync(0, "utf8"));
  const result = JSON.stringify(run(request));
  if (Buffer.byteLength(result) > 8 * 1024 * 1024) throw Error("Compiler graph output limit exceeded.");
  process.stdout.write(result);
} catch (error) {
  process.stdout.write(JSON.stringify({ protocol, status: "rejected", message: String(error.message).slice(0, 8192) }));
}
