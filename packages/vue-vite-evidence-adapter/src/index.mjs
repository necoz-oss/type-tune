import { createHash } from 'node:crypto';
import { existsSync, lstatSync, mkdirSync, readFileSync, realpathSync, renameSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const adapterId = 'type-tune-vite-vue-public-compiler-v1';
const supportedProfiles = [
  { vite: '7.2.2', pluginVue: '6.0.2', vue: '3.5.45', pluginSet: 'current' },
  { vite: '6.4.6', pluginVue: '5.2.4', vue: '3.5.45', pluginSet: 'legacy' },
];
const currentPlugins = [
  'vite:build-metadata', 'vite:watch-package-data', 'alias', 'vite:modulepreload-polyfill',
  'vite:resolve', 'vite:html-inline-proxy', 'vite:css', 'vite:esbuild', 'vite:json',
  'vite:wasm-helper', 'vite:worker', 'vite:asset', 'vite:vue', 'vite:wasm-fallback',
  'vite:define', 'vite:css-post', 'vite:build-html', 'vite:worker-import-meta-url',
  'vite:asset-import-meta-url', 'vite:force-amd-wrap-require', 'vite:force-systemjs-wrap-complete',
  'vite:prepare-out-dir',
  'commonjs', 'vite:data-uri', 'vite:rollup-options-plugins',
  'vite:dynamic-import-vars', 'vite:import-glob', adapterId, 'vite:build-import-analysis',
  'vite:esbuild-transpile', 'vite:terser', 'vite:license', 'vite:manifest', 'vite:ssr-manifest',
  'vite:reporter', 'vite:load-fallback',
];
const legacyPlugins = [
  'vite:build-metadata', 'vite:watch-package-data', 'alias', 'vite:modulepreload-polyfill',
  'vite:resolve', 'vite:html-inline-proxy', 'vite:css', 'vite:esbuild', 'vite:json',
  'vite:wasm-helper', 'vite:worker', 'vite:asset', 'vite:vue', 'vite:wasm-fallback',
  'vite:define', 'vite:css-post', 'vite:build-html', 'vite:worker-import-meta-url',
  'vite:asset-import-meta-url', 'vite:force-systemjs-wrap-complete',
  'commonjs', 'vite:data-uri', 'vite:rollup-options-plugins',
  'vite:dynamic-import-vars', 'vite:import-glob', adapterId, 'vite:build-import-analysis',
  'vite:esbuild-transpile', 'vite:terser', 'vite:manifest', 'vite:ssr-manifest',
  'vite:reporter', 'vite:load-fallback',
];

/**
 * Creates the fixed Vue plugin used for Issue #51 build evidence.
 * The wrapper only observes the public compiler-sfc calls made by plugin-vue.
 */
export function typeTuneVueEvidence({ projectRoot, evidenceFile = '.type-tune/vue-vite-build-evidence.json', ...unknown }) {
  if (Object.keys(unknown).length) throw new Error('Type Tune evidence rejects injected compiler or plugin instances');
  const root = realpathSync.native(path.resolve(projectRoot));
  if (evidenceFile !== '.type-tune/vue-vite-build-evidence.json') throw new Error('Type Tune evidence path is fixed by the supported integration');
  const projectRequire = createRequire(path.join(root, 'package.json'));
  const versions = { vite: readVersion('vite', projectRequire), pluginVue: readVersion('@vitejs/plugin-vue', projectRequire), vue: readVersion('vue', projectRequire) };
  const vuePlugin = projectRequire('@vitejs/plugin-vue');
  const compilerApi = projectRequire('vue/compiler-sfc');
  const compilerRequire = createRequire(projectRequire.resolve('vue/compiler-sfc'));
  if (readVersion('@vue/compiler-sfc', compilerRequire) !== versions.vue || compilerApi.version !== versions.vue) {
    throw new Error('Type Tune evidence rejects inconsistent Vue compiler versions');
  }
  const calls = [];
  const sfcSources = new Map();
  const templateAnalyses = new Map();
  const compilerInputs = new Map();
  const transformed = new Map();
  let configFile;
  let configFileDependencies = [];
  let pluginNames = [];
  let outputDir;
  let evidence;
  const wrappedCompiler = {
    ...compilerApi,
    parse(source, options) {
      const result = compilerApi.parse(source, options);
      const template = result.descriptor.template;
      sfcSources.set(canonicalPath(options.filename), {
        sourceSha256: sha256(source),
        templateStartOffset: template ? template.loc.start.offset : null,
        templateStartByte: template ? byteOffset(source, template.loc.start.offset) : null,
        templateLengthBytes: template ? Buffer.byteLength(template.content) : null,
        templateSha256: template ? sha256(template.content) : null,
        templateSource: template?.content ?? null,
      });
      return result;
    },
    compileScript(descriptor, options) {
      assertSupportedScriptOptions(options);
      const observedOptions = observeCompilerFileSystem(root, options, compilerInputs);
      const result = compilerApi.compileScript(descriptor, observedOptions);
      const outputSha256 = sha256(result.content);
      const callPath = relativeSfc(root, descriptor.filename);
      calls.push({
        callId: compilerCallId(callPath, options.inlineTemplate ? 'inline' : 'script', outputSha256, calls),
        path: callPath,
        kind: options.inlineTemplate ? 'inline' : 'script',
        sourceSha256: sfcSources.get(canonicalPath(descriptor.filename))?.sourceSha256,
        templateSha256: null,
        options: scriptOptions(options),
        outputSha256,
        outputCode: result.content,
      });
      if (options.inlineTemplate && descriptor.template) {
        // compileScript has already compiled this template internally using the SFC AST,
        // templateOptions, inline/isTS/binding metadata, and the scoped/CSS settings derived
        // from the descriptor. This second public compileTemplate call is only an AST replay
        // for source receipts. The adapter rejects preprocessors, custom transforms, and
        // non-default delimiters, so the replay sees the same raw template and parser options;
        // its output is not treated as proof of compileScript codegen semantics.
        const analysis = compilerApi.compileTemplate({
          ...options.templateOptions,
          source: descriptor.template.content,
          filename: descriptor.filename,
          id: options.id,
        });
        if (analysis.errors.length) throw new Error(`Type Tune evidence rejects template AST errors in ${descriptor.filename}`);
        templateAnalyses.set(callPath, compilerTemplateAnalysis(
          analysis.ast,
          sfcSources.get(canonicalPath(descriptor.filename)),
          descriptor.template.content,
        ));
      }
      return result;
    },
    compileTemplate(options) {
      assertSupportedTemplateOptions(options);
      const result = compilerApi.compileTemplate(options);
      if (result.errors.length) throw new Error(`Type Tune evidence rejects compiler errors in ${options.filename}`);
      const outputSha256 = sha256(result.code);
      const callPath = relativeSfc(root, options.filename);
      calls.push({
        callId: compilerCallId(callPath, 'separate', outputSha256, calls),
        path: callPath,
        kind: 'separate',
        sourceSha256: sfcSources.get(canonicalPath(options.filename))?.sourceSha256,
        templateSha256: sha256(options.source),
        options: templateOptions(options),
        outputSha256,
        outputCode: result.code,
      });
      templateAnalyses.set(callPath, compilerTemplateAnalysis(
        result.ast,
        sfcSources.get(canonicalPath(options.filename)),
        options.source,
      ));
      return result;
    },
  };

  return [
    vuePlugin({ compiler: wrappedCompiler }),
    {
      name: adapterId,
      enforce: 'post',
      configResolved(config) {
        const configRoot = canonicalPath(config.root);
        if (configRoot !== root) {
          throw new Error('Type Tune Vue evidence requires the configured project root');
        }
        pluginNames = config.plugins.map((plugin) => plugin.name);
        if (config.build.ssr || config.build.lib || config.mode !== 'production') {
          throw new Error('Type Tune Vue evidence supports only a production client build');
        }
        if (path.relative(root, path.resolve(configRoot, config.build.outDir)).replaceAll(path.sep, '/') !== 'dist'
          || config.build.assetsDir !== 'assets'
          || config.build.emptyOutDir === false
          || config.build.sourcemap
          || config.build.rollupOptions.input
          || config.build.rollupOptions.plugins?.length
          || config.build.rollupOptions.output) {
          throw new Error('Type Tune Vue evidence requires the fixed dist/assets production output configuration');
        }
        const profile = supportedProfiles.find(candidate =>
          candidate.vite === versions.vite && candidate.pluginVue === versions.pluginVue && candidate.vue === versions.vue);
        if (!profile) {
          throw new Error(`unsupported Vue build tool versions: ${JSON.stringify(versions)}`);
        }
        const allowedPlugins = profile.pluginSet === 'current' ? currentPlugins : legacyPlugins;
        if (JSON.stringify(pluginNames) !== JSON.stringify(allowedPlugins)) {
          throw new Error(`unsupported Vite plugin set: ${pluginNames.join(', ')}`);
        }
        configFile = config.configFile;
        configFileDependencies = config.configFileDependencies ?? [];
        outputDir = path.relative(root, path.resolve(configRoot, config.build.outDir)).replaceAll(path.sep, '/');
      },
      transform(code, id) {
        const cleanId = id.split('?')[0];
        if (!cleanId.endsWith('.vue')) return null;
        const sourceFile = normalizeId(cleanId);
        const isScriptModule = /(?:\?|&)vue&type=script(?:&|$)/.test(id);
        const isSfcWrapperModule = id === cleanId;
        const compilerOutputs = calls
          .filter((call) => normalizeId(path.resolve(root, call.path)) === sourceFile
            && ((isScriptModule && call.kind !== 'separate')
              || (isSfcWrapperModule && call.kind === 'separate')))
          .sort((left, right) => left.callId.localeCompare(right.callId, 'en'));
        if (compilerOutputs.length) {
          transformed.set(normalizeId(id), {
            sha256: sha256(code),
            compilerCallIds: compilerOutputs.map((call) => call.callId),
            compilerOutputs: compilerOutputs.map((call) => call.outputSha256),
          });
        }
        return null;
      },
      generateBundle(_options, bundle) {
        const chunks = [];
        for (const [fileName, item] of Object.entries(bundle)) {
          if (item.type !== 'chunk') continue;
          chunks.push({
            file: fileName,
            sha256: sha256(item.code),
            modules: Object.keys(item.modules).map(normalizeId).sort(),
          });
        }
        const byPath = new Map();
        for (const call of calls) {
          const previous = byPath.get(call.path) ?? [];
          previous.push(call);
          byPath.set(call.path, previous);
        }
        const sfc = [...byPath].sort(([a], [b]) => a.localeCompare(b, 'en')).map(([file, entries]) => {
          const id = canonicalPath(path.resolve(root, file));
          const outputRecords = [...transformed].filter(([moduleId]) =>
            sameFile(moduleId.split('?')[0], id) && chunks.some((chunk) => chunk.modules.includes(moduleId))
          );
          const moduleIds = outputRecords.map(([moduleId]) => moduleId);
          const chunk = chunks.find((entry) => entry.modules.some((moduleId) => moduleIds.includes(moduleId)));
          if (!outputRecords.length || !chunk) throw new Error(`Vite build output does not contain observed Vue module ${file}`);
          return {
            file,
            sourceSha256: entries[0].sourceSha256,
            templateAnalysis: templateAnalyses.get(file) ?? incompleteTemplateAnalysis(sfcSources.get(id)),
            calls: entries.map(({ outputCode: _outputCode, ...call }) => call),
            viteTransforms: outputRecords.map(([moduleId, output]) => ({
              moduleId,
              viteTransformSha256: output.sha256,
              compilerCallIds: output.compilerCallIds,
              compilerOutputSha256s: output.compilerOutputs,
            })),
            bundleFile: chunk.file,
            bundleSha256: chunk.sha256,
          };
        });
        if (!sfc.length) throw new Error('Type Tune evidence observed no compiled Vue SFCs');
        const source = {
          schemaVersion: 1,
          adapter: adapterId,
          adapterSourceSha256: sha256(readFileSync(fileURLToPath(import.meta.url), 'utf8').replace(/\r\n/g, '\n')),
          versions,
          projectRoot: '.',
          outputDir,
          plugins: pluginNames,
          configDependencies: configDependencyPaths(root, configFile, configFileDependencies),
          projectInputs: projectInputs(root, configFile, configFileDependencies, compilerInputs),
          sfc,
          chunks: chunks.sort((a, b) => a.file.localeCompare(b.file, 'en')),
          assertion: 'Public compiler calls and Vite outputs were observed by the adapter during this build.',
          verifiedByAdapter: true,
        };
        evidence = source;
      },
      writeBundle() {
        const destination = path.resolve(root, evidenceFile);
        if (!destination.startsWith(`${root}${path.sep}`)) throw new Error('evidence path escapes project root');
        const directory = path.dirname(destination);
        if (existsSync(directory) && lstatSync(directory).isSymbolicLink()) throw new Error('evidence directory is a symlink');
        mkdirSync(directory, { recursive: true });
        if (existsSync(destination) && lstatSync(destination).isSymbolicLink()) throw new Error('evidence file is a symlink');
        const temporary = `${destination}.${process.pid}.tmp`;
        writeFileSync(temporary, `${JSON.stringify(evidence, null, 2)}\n`, { flag: 'wx' });
        try { renameSync(temporary, destination); }
        catch (error) { try { require('node:fs').unlinkSync(temporary); } catch {} throw error; }
      },
    },
  ];
}

function readVersion(name, fromProject = require) {
  const resolved = fromProject.resolve(name);
  let directory = path.dirname(resolved);
  while (directory !== path.dirname(directory)) {
    const manifest = path.join(directory, 'package.json');
    if (existsSync(manifest)) {
      const value = JSON.parse(readFileSync(manifest, 'utf8'));
      if (value.name === name) return value.version;
    }
    directory = path.dirname(directory);
  }
  throw new Error(`cannot resolve package version for ${name}`);
}
function byteOffset(source, characterOffset) {
  return Buffer.byteLength(source.slice(0, characterOffset));
}
function incompleteTemplateAnalysis(source) {
  return {
    templateStartByte: source?.templateStartByte ?? null,
    templateLengthBytes: source?.templateLengthBytes ?? null,
    templateSha256: source?.templateSha256 ?? null,
    complete: false,
    expressionCount: 0,
    expressions: [],
  };
}
function compilerTemplateAnalysis(ast, sfc, templateSource) {
  const analysis = incompleteTemplateAnalysis(sfc);
  if (!ast || !sfc?.templateSource || sfc.templateSource !== templateSource) return analysis;
  const expressions = [];
  function visit(node) {
    if (node.type === 8) {
      return node.children.every(child => typeof child === 'string'
        ? child === ' + '
        : visit(child));
    }
    if (node.type === 0) return node.children.every(visit);
    if (node.type === 1) {
      return node.tagType === 0
        && ['div', 'span', 'p'].includes(node.tag)
        && node.props.length === 0
        && node.children.every(visit);
    }
    if (node.type === 2 || node.type === 3) return true;
    if (node.type === 12) return visit(node.content);
    if (node.type !== 5) return false;
    const location = node.content?.loc;
    if (!location) return false;
    let relativeStart = location.start.offset;
    let relativeEnd = location.end.offset;
    if (templateSource.slice(relativeStart, relativeEnd) !== location.source) {
      relativeStart -= sfc.templateStartOffset;
      relativeEnd -= sfc.templateStartOffset;
    }
    if (relativeStart < 0 || relativeEnd > templateSource.length || relativeEnd <= relativeStart) return false;
    const source = templateSource.slice(relativeStart, relativeEnd);
    if (!source || source !== location.source) return false;
    expressions.push({
      startByte: sfc.templateStartByte + byteOffset(templateSource, relativeStart),
      endByte: sfc.templateStartByte + byteOffset(templateSource, relativeEnd),
      source,
    });
    return true;
  }
  analysis.complete = ast.children.every(visit);
  analysis.expressions = expressions.sort((left, right) => left.startByte - right.startByte);
  analysis.expressionCount = analysis.complete ? analysis.expressions.length : 0;
  return analysis;
}
function sha256(value) {
  return createHash('sha256').update(value).digest('hex');
}
function normalizeId(value) {
  if (value.startsWith('\0')) return value;
  return path.resolve(value).replaceAll(path.sep, '/');
}
function canonicalPath(value) {
  return realpathSync.native(path.resolve(value));
}
function sameFile(left, right) {
  try { return canonicalPath(left) === canonicalPath(right); }
  catch { return false; }
}
function compilerCallId(file, kind, outputSha256, calls) {
  const occurrence = calls.filter((call) => call.path === file).length;
  return sha256(`${file}\0${kind}\0${occurrence}\0${outputSha256}`);
}
function observeCompilerFileSystem(root, options, compilerInputs) {
  if (options.fs !== undefined) throw new Error('Type Tune evidence rejects custom compiler file systems');
  return {
    ...options,
    fs: {
      fileExists(file) {
        return existsSync(file);
      },
      readFile(file) {
        const absolute = path.isAbsolute(file) ? path.resolve(file) : path.resolve(root, file);
        const canonical = canonicalPath(absolute);
        const relative = path.relative(root, canonical).replaceAll(path.sep, '/');
        if (!relative || relative.startsWith('../') || path.isAbsolute(relative)) {
          throw new Error(`Type Tune evidence rejects an external compiler input: ${file}`);
        }
        const content = readFileSync(canonical, 'utf8');
        const fingerprint = sha256(content);
        if (compilerInputs.has(relative) && compilerInputs.get(relative) !== fingerprint) {
          throw new Error(`Type Tune evidence observed a compiler input changing during the build: ${relative}`);
        }
        compilerInputs.set(relative, fingerprint);
        return content;
      },
      realpath(file) { return canonicalPath(file); },
    },
  };
}
function relativeSfc(root, filename) {
  const value = path.relative(root, canonicalPath(filename)).replaceAll(path.sep, '/');
  if (!value || value.startsWith('../') || path.isAbsolute(value) || !value.endsWith('.vue')) {
    throw new Error(`compiler call is outside the configured project root: ${filename}`);
  }
  return value;
}
function scriptOptions(options) {
  return {
    optionKeys: Object.keys(options).filter((key) => key !== 'fs').sort(),
    idSha256: sha256(options.id),
    inlineTemplate: options.inlineTemplate === true,
    isProd: options.isProd === true,
    sourceMap: options.sourceMap === true,
    customElement: options.customElement === true,
    genDefaultAs: options.genDefaultAs ?? null,
    templateOptions: compilerOptionsSummary(options.templateOptions?.compilerOptions ?? {}),
    propsDestructure: options.propsDestructure ?? false,
    hoistStatic: options.hoistStatic ?? true,
  };
}
function templateOptions(options) {
  return {
    optionKeys: Object.keys(options).filter((key) => key !== 'source').sort(),
    idSha256: sha256(options.id),
    ...compilerOptionsSummary(options.compilerOptions ?? {}),
    preprocessLang: options.preprocessLang ?? null,
    isProd: options.isProd === true,
    scoped: options.scoped === true,
    ssr: options.ssr === true,
    slotted: options.slotted === true,
  };
}
function compilerOptionsSummary(options) {
  return {
    optionKeys: Object.keys(options).filter((key) => key !== 'nodeTransforms' && key !== 'directiveTransforms').sort(),
    mode: options.mode ?? 'function',
    delimiters: options.delimiters ?? ['{{', '}}'],
    expressionPlugins: options.expressionPlugins ?? ['typescript'],
    transforms: options.nodeTransforms?.length ?? 0,
    directives: Object.keys(options.directiveTransforms ?? {}).sort(),
    scopeId: options.scopeId ?? null,
    sourceMap: options.sourceMap === true,
    bindingMetadataSha256: options.bindingMetadata === undefined ? null : sha256(JSON.stringify(stableValue(options.bindingMetadata))),
  };
}
function stableValue(value) {
  if (Array.isArray(value)) return value.map(stableValue);
  if (value && typeof value === 'object') {
    return Object.fromEntries(Object.keys(value).sort().map((key) => [key, stableValue(value[key])]));
  }
  if (typeof value === 'function') throw new Error('Type Tune evidence rejects executable compiler options');
  return value;
}
function assertSupportedScriptOptions(options) {
  const compilerOptions = options?.templateOptions?.compilerOptions ?? {};
  if ((compilerOptions.delimiters ?? ['{{', '}}']).join('\0') !== '{{\0}}') {
    throw new Error('Type Tune evidence requires default template delimiters');
  }
  if (options?.templateOptions?.preprocessLang) {
    throw new Error('Type Tune evidence does not support template preprocessors');
  }
  if (compilerOptions.nodeTransforms?.length || Object.keys(compilerOptions.directiveTransforms ?? {}).length) {
    throw new Error('Type Tune evidence does not support custom compiler transforms');
  }
}
function configDependencyPaths(root, configFile, configFileDependencies) {
  const configPath = configFile ? canonicalPath(configFile) : null;
  return [...new Set(configFileDependencies.filter(Boolean).map((file) => canonicalPath(file)))]
    .filter((file) => file !== configPath)
    .map((file) => {
      const relative = path.relative(root, file).replaceAll(path.sep, '/');
      if (!relative || relative.startsWith('../') || path.isAbsolute(relative)) {
        throw new Error('Vite config dependency is outside the project root');
      }
      return relative;
    })
    .sort((a, b) => a.localeCompare(b, 'en'));
}
function projectInputs(root, configFile, configFileDependencies, compilerInputs) {
  const paths = ['package.json', 'pnpm-lock.yaml', 'package-lock.json', 'yarn.lock'];
  for (const file of [configFile, ...configFileDependencies].filter(Boolean)) {
    const relative = path.relative(root, canonicalPath(file)).replaceAll(path.sep, '/');
    if (relative.startsWith('../') || path.isAbsolute(relative)) throw new Error('Vite config dependency is outside the project root');
    paths.push(relative);
  }
  for (const relative of compilerInputs.keys()) paths.push(relative);
  return [...new Set(paths)].sort((a, b) => a.localeCompare(b, 'en')).map((file) => {
    if (compilerInputs.has(file)) return { file, sha256: compilerInputs.get(file) };
    try { return { file, sha256: sha256(readFileSync(path.join(root, file))) }; }
    catch (error) { if (error.code === 'ENOENT') return { file, sha256: null }; throw error; }
  });
}
function assertSupportedTemplateOptions(options) {
  const compilerOptions = options.compilerOptions ?? {};
  if ((compilerOptions.delimiters ?? ['{{', '}}']).join('\0') !== '{{\0}}' ||
      compilerOptions.nodeTransforms?.length || Object.keys(compilerOptions.directiveTransforms ?? {}).length ||
      options.preprocessLang) {
    throw new Error('Type Tune evidence rejects custom delimiters, transforms, and preprocessors');
  }
}
