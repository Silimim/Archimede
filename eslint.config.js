import js from '@eslint/js';
import prettier from 'eslint-config-prettier';
import { defineConfig } from 'eslint/config';
import svelte from 'eslint-plugin-svelte';
import globals from 'globals';
import ts from 'typescript-eslint';
import svelteConfig from './ui/svelte.config.js';

export default defineConfig(
  {
    ignores: [
      'node_modules/',
      'target/',
      'ui/dist/',
      'crates/',
      // Worktree locali degli agenti (copie del progetto con i loro tsconfig).
      '.claude/',
      // Generato da tauri-specta.
      'ui/src/lib/bindings.ts',
    ],
  },
  js.configs.recommended,
  ts.configs.recommended,
  svelte.configs.recommended,
  prettier,
  svelte.configs.prettier,
  {
    languageOptions: {
      globals: { ...globals.browser },
    },
  },
  {
    files: ['*.js', 'scripts/**/*.mjs', 'ui/*.js', 'ui/*.ts'],
    languageOptions: {
      globals: { ...globals.node },
    },
  },
  {
    files: ['e2e/**/*.mjs'],
    languageOptions: {
      globals: { ...globals.node, ...globals.mocha },
    },
  },
  {
    files: ['**/*.svelte', '**/*.svelte.ts', '**/*.svelte.js'],
    languageOptions: {
      parserOptions: {
        parser: ts.parser,
        extraFileExtensions: ['.svelte'],
        svelteConfig,
      },
    },
  },
);
