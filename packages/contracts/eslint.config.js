import tseslint from 'typescript-eslint'

// The base preset wires the TypeScript parser and plugin without
// switching on any rule; the two rules below are the whole policy.
export default tseslint.config(
  { ignores: ['dist/'] },
  tseslint.configs.base,
  {
    files: ['**/*.ts'],
    rules: {
      // An interface type carries the I prefix followed by an
      // upper-case letter, so the shape of a name says what it is.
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
