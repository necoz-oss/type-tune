export const expectedOutcomes = Object.freeze({
  vue3: 'UNSUPPORTED',
  nuxt3: 'UNSUPPORTED',
  'nuxt3-pages': 'UNSUPPORTED',
  nuxt4: 'UNSUPPORTED',
  vue27: 'UNSUPPORTED',
  nuxt2: 'UNSUPPORTED',
});

// Validate exactly the fixtures requested, including missing and duplicate results.
export function validateOutcomes(names, summaries) {
  const errors = [];
  for (const name of names) {
    const matches = summaries.filter(summary => summary.name === name);
    if (!Object.hasOwn(expectedOutcomes, name) || matches.length !== 1 || matches[0].classification !== expectedOutcomes[name]) {
      errors.push(`${name}: expected ${expectedOutcomes[name] ?? 'known fixture'}, got ${matches.length === 1 ? matches[0].classification ?? 'missing classification' : `${matches.length} results`}`);
    }
  }
  for (const summary of summaries) {
    if (!names.includes(summary.name)) errors.push(`${summary.name}: unexpected result`);
  }
  return errors;
}

export function finishRun(names, summaries) {
  const errors = validateOutcomes(names, summaries);
  for (const error of errors) console.error(error);
  if (errors.length) process.exitCode = 1;
}
