const fs = require('node:fs');
const compiler = require('vue-template-compiler');
const source = fs.readFileSync('src/Card.vue', 'utf8');
const component = compiler.parseComponent(source);
if (!component.template) throw new Error('Missing template');
const result = compiler.compile(component.template.content);
if (result.errors.length) throw new Error(result.errors.join('\n'));
console.log('Vue 2 SFC template compiled');
