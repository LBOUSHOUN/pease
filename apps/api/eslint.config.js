import js from'@eslint/js';import tseslint from'typescript-eslint';export default tseslint.config({ignores:['dist','drizzle']},js.configs.recommended,...tseslint.configs.recommended);
import { createRequire } from 'module';

var require = createRequire(import.meta.url);
var module = { exports: {} };

