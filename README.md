# aspeed-data

The registers of ASPEED's management controllers, described once in YAML and turned into
Rust, C and Go code. [aspeed-rs](https://github.com/kyanitecomputer/aspeed-rs) and [mcu-runtime](https://github.com/kyanitecomputer/mcu-runtime) are
built on the result.

> **Experimental.** Expect breaking changes.

| Chip | Core | Rust | C | Go |
|---|---|:-:|:-:|:-:|
| AST1030 | Cortex-M4F | yes | | yes |
| AST1060 | Cortex-M4F | yes | | yes |
| AST2400 | ColdFire V1 | | yes | |
| AST2400 | ARM926EJ-S | yes | | yes |
| AST2500 | ColdFire V1 | | yes | |
| AST2500 | ARM1176JZF-S | yes | | yes |
| AST2600 SSP | Cortex-M3 | yes | | yes |
| AST2700 BootMCU | RISC-V (RV32IMC) | yes | | yes |
| AST2700 SSP and TSP | Cortex-M4F | yes | | yes |

## Layout

| Path | Holds |
|---|---|
| `data/registers/` | Register blocks, shared between chips. **Edit these** |
| `data/chips/` | What each chip has: peripherals, addresses, interrupts. **Edit these** |
| `aspeed-pac/`, `aspeed-c-pac/`, `aspeed-go-pac/` | Generated Rust, C and Go. Never edit them by hand |
| `aspeed-data-gen/` | The generator, on top of [our chiptool fork](https://github.com/kyanitecomputer/chiptool) |

## Change a register

You need [Dagger](https://dagger.io), which fetches the rest.

1. Edit the YAML. For a new peripheral add `data/registers/<name>_v1.yaml` and list it in the
   chips that have it.
2. `dagger call generate export --path ./`
3. `dagger call ci`
4. Commit the YAML and the generated code together.

A new chip is a new file in `data/chips/`. Set `arch` to `cortex-m`, `riscv`, `coldfire` or `bare`;
ColdFire chips get C headers, the others Rust. Rust chips also need a feature in
`aspeed-pac/Cargo.toml`. [docs/architecture.md](docs/architecture.md) explains the pipeline.

## Contributing

The [contributing guide](https://github.com/kyanitecomputer/.github/blob/main/CONTRIBUTING.md) applies to all Kyanite repositories.
Working with an LLM? [AGENTS.md](AGENTS.md) is written for it, and
[Using LLMs](https://github.com/kyanitecomputer/.github/blob/main/CONTRIBUTING.md#using-llms) has the
rules. Please report vulnerabilities [in private](https://github.com/kyanitecomputer/.github/blob/main/SECURITY.md).

## License

[Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
