# aspeed-data — Roadmap

The goal is one complete and correct register description per chip: every
register and field of the AST2400, AST2500, AST2600 and AST2700, from which
the Rust and Go access code is generated.

## Order

1. AST2600, main cores: `ast2600_arm.yaml`.
2. AST2500 and AST2400, main cores: `ast2500_arm.yaml`, `ast2400_arm.yaml`.
3. AST2700: `ast2700_arm.yaml`, `ast2700_bootmcu.yaml`, `ast2700_ssp.yaml`, `ast2700_tsp.yaml`.

Within a chip, the blocks that a boot loader and a BMC firmware need come
first: system control, SDRAM, flash, watchdogs, timers, Ethernet.

## Later

- Generator support for the cascaded interrupt controllers of the AST2700.
- Publish `aspeed-pac` to crates.io once the names are stable.
