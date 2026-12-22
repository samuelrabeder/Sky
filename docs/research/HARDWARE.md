# Hardware detection and model sizing

How Sky finds out what a machine can run and turns that into limits. Code: `crates/sky-hw` (detection, estimates), `crates/sky-resources` (profiles, plan, unloading). Decision record: [ADR 0021](../adr/0021-dynamic-resource-management.md).

## What is detected

| | Linux | Windows | macOS |
|---|---|---|---|
| Installed RAM | `/proc/meminfo` | `GlobalMemoryStatusEx` | `sysctl hw.memsize` |
| Available RAM | `/proc/meminfo` | `GlobalMemoryStatusEx` | not reported |
| CPU name | `/proc/cpuinfo` | registry | `sysctl` |
| CPU features (AVX2 and others) | yes | no | no |
| NVIDIA GPU | `nvidia-smi` | `nvidia-smi` | – |
| AMD GPU | `amdgpu` files in sysfs | no | – |
| Intel GPU | no | no | – |
| Apple silicon GPU | – | – | derived from the CPU name; shares RAM |

A missing tool or value never stops the app. If the installed RAM is unknown, Sky plans with 8 GiB and labels the limits as estimates. Without available RAM, no low-memory warning is raised: macOS has no single "available" figure, and a guess would cause false warnings. External tools get 3 seconds and at most 1 MiB of output.

## Profiles

| | Eco | Balanced (default) | Performance |
|---|---|---|---|
| RAM budget | 25 %, at least 2 GiB | 50 %, at least 3 GiB | 75 %, at least 4 GiB |
| GPU memory budget | 50 % | 90 % | 100 % |
| Unload after idle time | 2 min | 10 min | 60 min |
| Models kept loaded | 1 | 1 (2 from 20 GiB of GPU memory) | 2 (3 from 20 GiB, or shared memory with 32 GiB RAM) |
| Largest context window | 4,096 | 16,384 | 65,536 |
| Split between GPU and CPU | no | yes | yes |

The GPU percentages apply to the card's total memory minus 512 MiB for the desktop. On Apple silicon the GPU share is 66 % of RAM, or 75 % above 36 GiB, and never more than the RAM budget. "Custom" uses the Balanced values with the user's own budgets and idle time.

## Estimating a model

Memory = weights + KV cache + overhead.

- **Weights:** the file size reported by the server.
- **KV cache:** computed from the model's layers and heads if the server reports them (Ollama does). Otherwise a rule of thumb from the parameter count, chosen to be too high rather than too low for small models.
- **Overhead:** 300 MiB plus 2 % of the weights.

Sky then tries, in this order: everything on the GPU, a GPU/CPU split with at least 25 % on the GPU, CPU only. At each step it shrinks the context window, down to 2,048 tokens, before it gives up. Every reduction produces a notice for the user. For Ollama, Sky never requests less than the server's own default of 4,096 tokens unless the model was trained for less.

## Not verified

- No estimate has been compared with a real model: the development environment cannot download one. `sky-bench ollama` is the tool for that.
- No GPU has been used. The GPU parsers are tested with captured or constructed output only.
- Windows and macOS detection runs only as a unit test in the public CI, not on a user's machine.
- Free GPU memory is not polled while the app runs.
