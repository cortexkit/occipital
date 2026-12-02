# ChatGPT served-tier reader samples

Each directory contains the `run.status` response body and the export segment
and attempt facts from a fresh synthetic ChatGPT sign-in run. The test requested
`ultrafast` and its loopback provider responded with `service_tier: "default"`.
It uses the production serve adapter and export serializers, without a live
account or provider. The `before` files were emitted with the old normalizer;
the `after` files were emitted with the updated normalizer.

The status keeps `usage.service_tier_applied: "ultrafast"` and the generation's
token and timing fields. It no longer carries `usage.service_tier_served` or
`usage.generation[0].service_tier`. The segment still counts the tokens in
`usage`, but has no `usage_by_service_tier` member. The attempt keeps its request
tier and token usage but has no `usage_by_model[0].served_service_tier`.
An absent field means the backend did not report what it served; it does not
confirm the tier that was requested or imply that standard was served.

The samples come from two separate test runs. Run/fact identifiers and timing
metadata vary independently of the tier change. Already stored facts are not
rewritten by this change.

Reproduce on a checkout containing the test by setting
`BROCA_SERVICE_TIER_SAMPLES_DIR` to an absolute output directory and running:

```sh
nice -n 10 env CARGO_INCREMENTAL=0 cargo nextest run --locked \
  -p broca-module-serve -F test-clock \
  -E 'test(=executor::tests::chatgpt_service_tier_admission_does_not_require_api_prices)'
```

With the old normalizer, the test writes the samples before failing its first
served-tier absence assertion. `shasum -a 256 -c SHA256SUMS` checks the captured
sample files.
