## Summary

<!-- Briefly describe what changed and why. Link any related issue (`Fixes #...`). -->

## Verification

Check the gates you ran (note whether they ran on `cloud-build` or locally):

- [ ] Rust (`cargo check`, `clippy -D warnings`, `fmt --check`, `nextest`, doctests)
- [ ] Frontend (`npm --prefix ui run build`, `lint`, `test:run`)
- [ ] Python (`ruff check scripts`, `.venv/bin/python -m unittest discover -s scripts/tests`)
- [ ] Docs (`test_docs_consistency.py`, `test_readme_claims.py`, `test_agents_claims.py`)
- [ ] Manual / visual check (describe viewport, theme, or desktop behavior if UI changed)

## Checklist

- [ ] Changes are scoped to the PR objective (no unrelated refactors or leftover debug code).
- [ ] No credentials, tokens, cookies, personal library paths, or unredacted logs are included.
- [ ] Documentation is updated if user-facing behavior or claims changed.
