## Summary

Describe the user-visible change and the current product behavior it addresses.

## Related issues

List public issues only, when applicable. Do not mark a broad tracking issue complete when this PR delivers only one slice. Keep private work references and mappings outside public artifacts.

## Verification

- [ ] `cargo fmt --all -- --check`
- [ ] Relevant tests and checks are listed below with their results.
- [ ] Exact-head GitHub checks have completed.
- [ ] Branch/ref names, commit messages, PR metadata and published verification evidence are public-safe; no private identifiers or restricted content are disclosed.

Commands run and results:

```text
<command> — <result>
```

## Safety and compatibility

Describe permission, credential, filesystem, provider, platform, or compatibility effects. State what the evidence does not establish.

Apply the [product security policy](https://github.com/rejenttai/rejentt/blob/main/SECURITY.md) to the affected boundaries.
Summarize security impact, relevant abuse/denial and regression checks, residual
risk and evidence limits, or explain why no security-sensitive behavior changes.
Keep exploit details, secrets and restricted evidence in authorized private
channels; do not publish them in the PR. Existing review and CI requirements
remain unchanged.

## Merge risk

- Door: <two-way (straightforward to revert) / one-way (difficult to reverse)>
- Blast radius: <small / medium / large>
