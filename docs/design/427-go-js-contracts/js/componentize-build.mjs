import { componentize } from '@bytecodealliance/componentize-js';
import { writeFile } from 'node:fs/promises';
const { component } = await componentize({ sourcePath: 'componentize-app.js', witPath: 'wit', worldName: 'w', disableFeatures: ['random','stdio','clocks','http','fetch-event'] });
await writeFile('app.component.wasm', component);
