# Simulation golden values

One flat JSON file per scenario test in `../sim.rs`, mapping a metric name to its
recorded value for the default seed (1). Every metric is lower-is-better; a test
fails as a target miss when a value is more than 10% (plus a small absolute slack)
above its golden value. `null` means no value has been recorded yet.

Record or update after an intended change:

    SEEDPIPE_SIM_BLESS=1 cargo test -p seedpipe-testkit --test sim

`regression_seeds.txt` lists random-mix seeds that once failed; `sim_seeds.rs`
always runs them.
