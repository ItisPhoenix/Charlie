import cloudflare from "@cloudflare/oxlint-config";
import { defineConfig } from "oxlint";

export default defineConfig({
  extends: [cloudflare],
  env: cloudflare.env,
  ignorePatterns: [...cloudflare.ignorePatterns, "src/vendor/**"],
  rules: {
    // Rules set to "error" were enabled one at a time and fixed to a
    // clean lint. Rules kept "off" carry a per-rule reason and the
    // trigger to revisit them; do not re-enable them in a batch.
    "eslint/curly": "off", // style: codebase-wide brace style; revisit with a formatter-led style pass
    "typescript/array-type": "off", // style: preset generic Array<T> is 135 findings (>40); revisit as a dedicated array-style pass
    "typescript/no-unsafe-type-assertion": "off", // structural: assertion-density pass needed (stage.ts typing); revisit with assertion-typing pass
    "import/consistent-type-specifier-style": "off", // style: 101 findings across 30 files (>40); revisit as a dedicated import-style pass
    "unicorn/numeric-separators-style": "off", // style: 58 findings (>40 batch threshold); revisit as a standalone numeric-separator autofix pass
    "quality/no-known-value-widening": "off", // structural: widening sites in character/settings typing; revisit with typing pass
    "eslint/no-promise-executor-return": "error", // scripts/*.mjs exempt via override (7 sites, out of scope)
    "eslint/no-console": "off", // scoped: enabled for src/** via overrides below; scripts/*.mjs exempt (operator CLI output)
    "unicorn/catch-error-name": "error",
    "quality/no-chained-type-assertions": "off", // structural: chained assertions tied to the unsafe-assertion pass; revisit with assertion-typing pass
    "quality/no-unsafe-dictionary-type": "off", // structural: dictionary-type sites in runtime state; revisit with typing pass
    "unicorn/consistent-function-scoping": "off", // structural: hoisting nested functions touches closures/state; revisit per file with tests
    "typescript/use-unknown-in-catch-callback-variable": "error",
    "unicorn/prefer-dom-node-append": "off", // style: DOM append-style sites; revisit with a DOM-helper pass
    "typescript/no-unnecessary-type-assertion": "error",
    "unicorn/prefer-single-call": "error",
    "unicorn/prefer-at": "error",
    "unicorn/prefer-string-replace-all": "error",
    "typescript/no-unsafe-assignment": "off", // structural: unsafe assignments from bridge/IPC values; revisit with bridge typing pass
    "react-hooks/exhaustive-deps": "error",
    "import/no-namespace": "off", // structural: namespace-import sites; revisit with an import-surface pass
    "typescript/no-non-null-assertion": "error",
    "react/set-state-in-effect": "error",
    "unicorn/prefer-string-raw": "error",
    "typescript/unbound-method": "error",
    "typescript/no-unsafe-member-access": "off", // structural: unsafe member access on bridge/IPC values; revisit with bridge typing pass
    "eslint/no-useless-assignment": "error",
    "eslint/prefer-const": "error",
    "eslint/no-unused-vars": "error",
    "typescript/consistent-type-imports": "error",
    "unicorn/no-useless-spread": "error",
    "typescript/no-floating-promises": "error",
    "unicorn/prefer-import-meta-properties": "error",
    "typescript/no-misused-promises": "error",
    "react/refs": "error",
    "quality/no-array-filter-map": "error",
    "unicorn/prefer-structured-clone": "error",
    "quality/no-unknown-returns": "error",
    "react/no-unescaped-entities": "error",
    "eslint/eqeqeq": "error",
    "unicorn/prefer-number-properties": "error",
    "unicorn/prefer-set-has": "error",
  },
  overrides: [
    {
      // no-console is on for application code only (see the scoped-off
      // top-level rule); scripts/*.mjs are operator CLI tools whose
      // console output is their user interface.
      files: ["src/**/*.{ts,tsx}"],
      rules: {
        "eslint/no-console": "error",
      },
    },
    {
      // 7 executor-return sites in operator scripts; outside this migration's scope.
      files: ["scripts/**/*.mjs"],
      rules: {
        "eslint/no-console": "off",
        "eslint/no-promise-executor-return": "off",
      },
    },
  ],
});
