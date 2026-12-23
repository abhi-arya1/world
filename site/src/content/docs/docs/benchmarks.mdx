---
title: Benchmarks
description: World vs computer-use-linux and cua-driver across 10 public CUA Driver Bench desktop tasks.
---

We ran World against [`computer-use-linux`](https://github.com/agent-sh/computer-use-linux) and [`cua-driver`](https://github.com/trycua/cua) on 10 public [CUA Driver Bench](https://github.com/trycua/cua/tree/main/libs/cua-driver-bench) desktop tasks on Linux X11, using the same model (`claude-haiku-5.5`, low thinking) and identical prompts.

## Summary

| Tool | MCP tools | Passed | Mean score | Total cost | Wall time | Tool calls | Tool errors |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **World** | 5 | **10/10** | **100.0%** | **$0.060** | **354s** | **107** | **0** |
| `computer-use-linux` | 21 | 10/10 | 100.0% | $0.392 | 436s | 208 | 9 |
| `cua-driver` | 66 | 8/10 | 88.5% | $0.243 | 537s | 175 | 58 |

- **6.6x cheaper** than `computer-use-linux` and **4.1x cheaper** than `cua-driver` across the full suite.
- **1.5x faster** than `cua-driver` and **19% faster** than `computer-use-linux`, with about half as many tool calls (107 vs 208).
- **Zero tool errors** across all 10 tasks (vs 9 and 58).

On the two web-form tasks (`WEB-01` and `WEB-02`), World matched [`agent-browser`](https://github.com/vercel-labs/agent-browser) (2/2 passed; $0.0049 vs $0.0051).

## Per-task breakdown

| Task | Description | World | `computer-use-linux` | `cua-driver` |
| --- | --- | --- | --- | --- |
| `CDB-G02` | Multi-app workflow | $0.0385 · 188.9s · 42 calls | $0.3259 · 236.2s · 116 calls | $0.2111 · 314.3s · 56 calls (85%) |
| `IR-03` | Dialog recovery | $0.0058 · 29.8s · 17 calls | $0.0138 · 29.6s · 18 calls | $0.0057 · 31.0s · 19 calls |
| `WEB-02` | Multi-step web form | $0.0025 · 36.3s · 7 calls | $0.0090 · 45.5s · 18 calls | $0.0036 · 27.0s · 14 calls (0%) |
| `WEB-01` | Web form fill | $0.0023 · 30.6s · 10 calls | $0.0065 · 44.8s · 9 calls | $0.0061 · 45.6s · 16 calls |
| `IR-04` | Modal & settings | $0.0027 · 13.7s · 9 calls | $0.0052 · 10.3s · 9 calls | $0.0049 · 30.4s · 18 calls |
| `IR-01` | App interruption | $0.0025 · 17.0s · 7 calls | $0.0074 · 16.9s · 10 calls | $0.0025 · 17.4s · 11 calls |
| `MB-09` | Text selection | $0.0023 · 14.1s · 6 calls | $0.0091 · 12.4s · 5 calls | $0.0023 · 19.4s · 10 calls |
| `IR-02` | Controls & apply | $0.0016 · 10.6s · 4 calls | $0.0047 · 9.7s · 7 calls | $0.0024 · 18.6s · 10 calls |
| `MB-11` | Target precision | $0.0010 · 7.1s · 3 calls | $0.0086 · 25.5s · 14 calls | $0.0023 · 18.4s · 10 calls |
| `MB-10` | Shortcut & confirm | $0.0006 · 5.4s · 2 calls | $0.0021 · 5.3s · 2 calls | $0.0020 · 14.4s · 11 calls |

## Why the gap is this large

1. **Small tool surface.** World exposes 5 MCP tools by default instead of 21–66, so the model spends far fewer input tokens on tool definitions and makes fewer wrong calls.
2. **Accessibility tree first.** Reading buttons, inputs, and window bounds directly from macOS Accessibility / Linux AT-SPI2 avoids burning full-resolution screenshot loops just to find a coordinate.
3. **Batched actions.** Multi-step sequences (click, type, press Enter, wait) run in one `world run` call instead of separate model round-trips.
