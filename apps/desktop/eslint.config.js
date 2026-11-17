import pluginVue from 'eslint-plugin-vue'
import tseslint from 'typescript-eslint'

// eslint-plugin-vue exports its flat presets as array-like objects;
// Array.from turns them into plain arrays tseslint.config accepts.
// The TypeScript preset comes first because its base entry carries no
// file filter; the Vue entries then restore the SFC parser for .vue.
const vue = Array.from(pluginVue.configs['flat/recommended'])

export default tseslint.config(
  // src-tauri holds Rust and Tauri's build artifacts, neither of
  // which belongs to the web lint.
  { ignores: ['dist/', 'src-tauri/'] },
  tseslint.configs.recommended,
  ...vue,
  {
    files: ['**/*.vue'],
    languageOptions: {
      parserOptions: { parser: tseslint.parser },
    },
  },
  {
    files: ['**/*.ts', '**/*.vue'],
    rules: {
      // An interface type carries the I prefix followed by an
      // upper-case letter, so the shape of a name says what it is;
      // the file keeps the concept's own name.
      '@typescript-eslint/naming-convention': [
        'error',
        {
          selector: 'interface',
          format: ['PascalCase'],
          prefix: ['I'],
        },
      ],
      // The caller-facing surface of a class is written on each
      // member: methods say public, and a constructor never does.
      '@typescript-eslint/explicit-member-accessibility': [
        'error',
        {
          accessibility: 'explicit',
          overrides: {
            constructors: 'no-public',
            methods: 'explicit',
          },
        },
      ],
    },
  },
)
