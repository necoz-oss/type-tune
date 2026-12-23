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
  const duplicateFunctionStarted = performance.now();
  const duplicateFunctionHeapBefore = process.memoryUsage().heapUsed;
  const duplicateFunctionGroups = request.includeDuplicates
    ? duplicateFunctions(ts, program, root, readFile, loaded)
    : [];
  const duplicateFunctionAnalysis = request.includeDuplicates ? elapsed(duplicateFunctionStarted) : 0;
  const duplicateFunctionHeapDeltaBytes = request.includeDuplicates
    ? process.memoryUsage().heapUsed - duplicateFunctionHeapBefore
    : 0;
  const duplicateAnalysis = request.includeDuplicates ? elapsed(duplicateStarted) : 0;
  return {
    protocol, status: "complete", compilerVersion: ts.version, mode, sources, edges,
    metadata: [...inputs].filter(([name]) => identities.get(name).role === "metadata"), duplicateGroups, duplicateFunctionGroups,
    timings: { startup, compilerLoad, config, program: programMs, graph, duplicateAnalysis, duplicateFunctionAnalysis, duplicateFunctionHeapDeltaBytes },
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

// Deliberately small grammar: arithmetic/boolean expressions, literals, local const/let,
// blocks, return and if. Checker symbols give parameters and locals binding identity.
class UnsupportedFunction extends Error {}

function duplicateFunctions(ts, program, root, readProjectText, loaded) {
  const checker = program.getTypeChecker();
  const buckets = new Map();
  const packageCache = new Map();
  const loadedByKey = new Map([...loaded].map(([name, identity]) => [key(name), identity]));
  let count = 0;
  function signatureTypeIdentity(type, budget, active = new Set(), depth = 0) {
    if (++budget.count > 64 || depth > 12) throw new UnsupportedFunction("signature type identity exceeds its bound");
    if (type.flags & (ts.TypeFlags.Any | ts.TypeFlags.Unknown | ts.TypeFlags.TypeParameter | ts.TypeFlags.Intersection)) {
      throw new UnsupportedFunction("ambiguous signature type");
    }
    if (type.flags & ts.TypeFlags.StringLiteral) return `string-literal:${JSON.stringify(type.value)}`;
    if (type.flags & ts.TypeFlags.NumberLiteral) return `number-literal:${String(type.value)}`;
    if (type.flags & ts.TypeFlags.BooleanLiteral) return `boolean-literal:${type.intrinsicName}`;
    for (const [flag, name] of [
      [ts.TypeFlags.String, "string"], [ts.TypeFlags.Number, "number"], [ts.TypeFlags.Boolean, "boolean"],
      [ts.TypeFlags.BigInt, "bigint"], [ts.TypeFlags.ESSymbol, "symbol"], [ts.TypeFlags.Void, "void"],
      [ts.TypeFlags.Undefined, "undefined"], [ts.TypeFlags.Null, "null"],
    ]) if (type.flags & flag) return name;
    if (type.flags & ts.TypeFlags.Union) {
      const members = type.types.map(member => signatureTypeIdentity(member, budget, active, depth + 1)).sort(compareText);
      return `union:${JSON.stringify(members)}`;
    }
    if (!(type.flags & ts.TypeFlags.Object) || active.has(type)) throw new UnsupportedFunction("unsupported signature type shape");
    const symbol = type.aliasSymbol ?? type.getSymbol?.();
    if (!symbol || !symbol.declarations?.length || symbol.declarations.length > 32 || String(symbol.escapedName).length > 256) {
      throw new UnsupportedFunction("signature type has no bounded stable declaration identity");
    }
    const origins = symbol.declarations.map(declaration => {
      const source = declaration.getSourceFile();
      const logical = absolute(source.fileName);
      const identity = loaded.get(logical) ?? loadedByKey.get(key(logical));
      if (!identity || !withinRoot(root, identity.logical)) throw new UnsupportedFunction("signature type declaration is outside the authorized project boundary");
      const sourcePath = path.relative(root, identity.logical).split(path.sep).join("/");
      if (sourcePath.length > 2048) throw new UnsupportedFunction("signature type source identity is too long");
      return `${sourcePath}#${ts.SyntaxKind[declaration.kind]}#${declaration.getStart(source)}`;
    }).sort(compareText);
    const nextActive = new Set(active);
    nextActive.add(type);
    const typeArguments = type.aliasTypeArguments ??
      ((type.objectFlags & ts.ObjectFlags.Reference) ? checker.getTypeArguments(type) : []);
    const args = typeArguments.map(argument => signatureTypeIdentity(argument, budget, nextActive, depth + 1));
    return `symbol:${String(symbol.escapedName)}:${JSON.stringify(origins)}<${args.join(",")}>`;
  }
  function encode(node, bindings, depth, budget) {
    if (++budget.count > 400 || depth > 32) throw new UnsupportedFunction("AST traversal exceeds its bound");
    if (ts.isIdentifier(node)) {
      const symbol = checker.getSymbolAtLocation(node);
      if (!symbol || !bindings.has(symbol)) throw new UnsupportedFunction("external or unresolved reference");
      return `id:${bindings.get(symbol)}`;
    }
    if ([ts.SyntaxKind.NumericLiteral, ts.SyntaxKind.StringLiteral, ts.SyntaxKind.NoSubstitutionTemplateLiteral].includes(node.kind)) return `${ts.SyntaxKind[node.kind]}:${node.text}`;
    if ([ts.SyntaxKind.TrueKeyword, ts.SyntaxKind.FalseKeyword, ts.SyntaxKind.NullKeyword].includes(node.kind)) return ts.SyntaxKind[node.kind];
    if (ts.isBlock(node)) return `block(${node.statements.map(s => encode(s, bindings, depth + 1, budget)).join(",")})`;
    if (ts.isReturnStatement(node)) return `return(${node.expression ? encode(node.expression, bindings, depth + 1, budget) : ""})`;
    if (ts.isVariableStatement(node)) {
      const list = node.declarationList;
      if (!(list.flags & ts.NodeFlags.Const) || list.declarations.some(d => !ts.isIdentifier(d.name) || !d.initializer)) throw new UnsupportedFunction("unsupported local declaration");
      return `const(${list.declarations.map(d => `${encode(d.name, bindings, depth + 1, budget)}=${encode(d.initializer, bindings, depth + 1, budget)}`).join(",")})`;
    }
    if (ts.isIfStatement(node)) return `if(${encode(node.expression, bindings, depth + 1, budget)},${encode(node.thenStatement, bindings, depth + 1, budget)},${node.elseStatement ? encode(node.elseStatement, bindings, depth + 1, budget) : ""})`;
    if (ts.isExpressionStatement(node)) return `expr(${encode(node.expression, bindings, depth + 1, budget)})`;
    if (ts.isParenthesizedExpression(node)) return encode(node.expression, bindings, depth + 1, budget);
    if (ts.isPrefixUnaryExpression(node)) {
      if (![ts.SyntaxKind.PlusToken, ts.SyntaxKind.MinusToken, ts.SyntaxKind.ExclamationToken, ts.SyntaxKind.TildeToken].includes(node.operator)) throw new UnsupportedFunction("unsupported unary operator");
      return `prefix:${node.operator}(${encode(node.operand, bindings, depth + 1, budget)})`;
    }
    if (ts.isBinaryExpression(node)) {
      if (![ts.SyntaxKind.PlusToken, ts.SyntaxKind.MinusToken, ts.SyntaxKind.AsteriskToken, ts.SyntaxKind.SlashToken, ts.SyntaxKind.PercentToken,
        ts.SyntaxKind.AsteriskAsteriskToken, ts.SyntaxKind.LessThanToken, ts.SyntaxKind.LessThanEqualsToken, ts.SyntaxKind.GreaterThanToken,
        ts.SyntaxKind.GreaterThanEqualsToken, ts.SyntaxKind.EqualsEqualsToken, ts.SyntaxKind.EqualsEqualsEqualsToken,
        ts.SyntaxKind.ExclamationEqualsToken, ts.SyntaxKind.ExclamationEqualsEqualsToken, ts.SyntaxKind.AmpersandAmpersandToken,
        ts.SyntaxKind.BarBarToken, ts.SyntaxKind.QuestionQuestionToken, ts.SyntaxKind.BarToken, ts.SyntaxKind.AmpersandToken,
        ts.SyntaxKind.CaretToken, ts.SyntaxKind.LessThanLessThanToken, ts.SyntaxKind.GreaterThanGreaterThanToken,
        ts.SyntaxKind.GreaterThanGreaterThanGreaterThanToken].includes(node.operatorToken.kind)) throw new UnsupportedFunction("unsupported binary operator");
      return `binary:${node.operatorToken.kind}(${encode(node.left, bindings, depth + 1, budget)},${encode(node.right, bindings, depth + 1, budget)})`;
    }
    if (ts.isConditionalExpression(node)) return `conditional(${encode(node.condition, bindings, depth + 1, budget)},${encode(node.whenTrue, bindings, depth + 1, budget)},${encode(node.whenFalse, bindings, depth + 1, budget)})`;
    throw new UnsupportedFunction(`unsupported syntax ${ts.SyntaxKind[node.kind]}`);
  }
  for (const source of program.getSourceFiles()) {
    const identity = loadedImplementationSource(root, loaded, loadedByKey, source.fileName);
    if (!identity || identity.role !== "implementation" || source.isDeclarationFile) continue;
    for (const node of source.statements) {
      let fn, name, kind;
      if (ts.isFunctionDeclaration(node) && node.name && node.modifiers?.some(m => m.kind === ts.SyntaxKind.ExportKeyword) && !node.modifiers.some(m => m.kind === ts.SyntaxKind.DefaultKeyword)) { fn = node; name = node.name.text; kind = "functionDeclaration"; }
      else if (ts.isVariableStatement(node) && node.declarationList.flags & ts.NodeFlags.Const && node.modifiers?.some(m => m.kind === ts.SyntaxKind.ExportKeyword) && node.declarationList.declarations.length === 1) {
        const d = node.declarationList.declarations[0];
        if (ts.isIdentifier(d.name) && d.initializer && ts.isArrowFunction(d.initializer)) { fn = d.initializer; name = d.name.text; kind = "arrowFunction"; }
      }
      if (!fn || !fn.body || fn.typeParameters?.length || fn.asteriskToken || fn.modifiers?.some(m => m.kind === ts.SyntaxKind.AsyncKeyword)) continue;
      const symbol = checker.getSymbolAtLocation(ts.isFunctionDeclaration(node) ? node.name : node.declarationList.declarations[0].name);
      if (symbol?.declarations?.filter(d => ts.isFunctionDeclaration(d)).length > 1) continue;
      if (fn.parameters.some(p => !ts.isIdentifier(p.name) || p.initializer || p.questionToken || p.dotDotDotToken || !p.type)) continue;
      try {
        const bindings = new Map();
        fn.parameters.forEach((p, i) => {
          const parameterSymbol = checker.getSymbolAtLocation(p.name);
          if (!parameterSymbol || bindings.has(parameterSymbol)) throw new UnsupportedFunction("unresolved or ambiguous parameter binding");
          bindings.set(parameterSymbol, `p${i}`);
        });
        const localDecls = [];
        function collect(n) { if (ts.isVariableDeclaration(n) && ts.isIdentifier(n.name)) localDecls.push(n); ts.forEachChild(n, collect); }
        collect(fn.body);
        if (localDecls.some(d => !d.initializer || !(d.parent.flags & ts.NodeFlags.Const))) continue;
        localDecls.forEach((d, i) => {
          const localSymbol = checker.getSymbolAtLocation(d.name);
          if (!localSymbol || bindings.has(localSymbol)) throw new UnsupportedFunction("unresolved or ambiguous local binding");
          bindings.set(localSymbol, `l${i}`);
        });
        const parameterTypes = fn.parameters.map(p => checker.getTypeAtLocation(p));
        const signatureDecl = checker.getSignatureFromDeclaration(fn);
        const returnType = fn.type ? checker.getTypeFromTypeNode(fn.type) : signatureDecl && checker.getReturnTypeOfSignature(signatureDecl);
        if (!returnType || [...parameterTypes, returnType].some(t => t.flags & (ts.TypeFlags.Any | ts.TypeFlags.Unknown | ts.TypeFlags.TypeParameter))) continue;
        const typeBudget = { count: 0, depth: 0 };
        const signature = parameterTypes.map(t => signatureTypeIdentity(t, typeBudget)).join(",") + `)->${signatureTypeIdentity(returnType, typeBudget)}`;
        const keyText = `${kind}|${signature}|${encode(fn.body, bindings, 0, { count: 0 })}`;
        if (keyText.length > 12000) continue;
        const pos = source.getLineAndCharacterOfPosition(node.getStart(source));
        const declaration = { name, kind, sourcePath: path.relative(root, identity.logical).split(path.sep).join("/"), line: pos.line + 1, column: pos.character + 1, packageName: packageNameForSource(root, identity.logical, readProjectText, packageCache) };
        const bucket = buckets.get(keyText) ?? [];
        bucket.push(declaration); buckets.set(keyText, bucket);
        if (++count > 10000) throw Error("Function duplicate declaration limit exceeded.");
      } catch (error) {
        if (error instanceof UnsupportedFunction) continue;
        throw error;
      }
    }
  }
  return [...buckets].filter(([, ds]) => ds.length > 1).map(([keyText, declarations]) => ({
    fingerprint: digest(keyText), matchingEvidence: "exact normalized AST and checker-resolved parameter/local bindings and signature type declaration identities; supported expression subset only",
    declarations: declarations.sort((a,b) => compareText(a.sourcePath,b.sourcePath) || a.line-b.line || a.column-b.column || compareText(a.name,b.name)),
  })).sort((a,b) => compareText(a.fingerprint,b.fingerprint));

}

function packageNameForSource(root, fileName, readProjectText, packageCache) {
  let directory = path.dirname(fileName);
  const visited = [];
  while (withinRoot(root, directory)) {
    const cacheKey = key(absolute(directory));
    if (packageCache.has(cacheKey)) return packageCache.get(cacheKey);
    visited.push(directory);
    const manifest = path.join(directory, "package.json");
    try {
      let text;
      try {
        const canonical = absolute(fs.realpathSync.native(manifest));
        text = withinRoot(root, canonical) && key(canonical) === key(absolute(manifest)) ? readProjectText(manifest) : undefined;
      } catch (error) {
        if (error.code !== "ENOENT" && error.code !== "ENOTDIR") throw error;
      }
      if (text !== undefined) {
        const name = JSON.parse(text).name ?? null;
        for (const dir of visited) packageCache.set(key(absolute(dir)), name);
        return name;
      }
    } catch (error) { throw Error(`Cannot inspect package boundary ${manifest}: ${error.message}`); }
    if (key(absolute(directory)) === key(root)) break;
    directory = path.dirname(directory);
  }
  for (const dir of visited) packageCache.set(key(absolute(dir)), null);
  return null;
}

function withinRoot(root, fileName) {
  const relative = path.relative(root, absolute(fileName));
  return relative === "" || (!path.isAbsolute(relative) && relative.split(path.sep)[0] !== "..");
}

function loadedImplementationSource(root, loaded, loadedByKey, fileName) {
  const logical = absolute(fileName);
  const identity = loaded.get(logical) ?? loadedByKey.get(key(logical));
  return identity?.role === "implementation" && withinRoot(root, identity.logical) ? identity : undefined;
}

function structuralDuplicateGroups(ts, program, root, readProjectText, loaded) {
  const checker = program.getTypeChecker();
  const options = program.getCompilerOptions();
  const buckets = new Map();
  const packageCache = new Map();
  const loadedByKey = new Map([...loaded].map(([name, identity]) => [key(name), identity]));
  let exportedTypeCount = 0;
  for (const source of program.getSourceFiles()) {
    const identity = loadedImplementationSource(root, loaded, loadedByKey, source.fileName);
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
        packageName: packageNameForSource(root, identity.logical, readProjectText, packageCache),
      };
      const entry = buckets.get(shape.key) ?? { shape: shape.json, declarations: [] };
      entry.declarations.push(declaration);
      buckets.set(shape.key, entry);
    }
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
