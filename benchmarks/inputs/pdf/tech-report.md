---
title: Distributed Document Pipeline Technical Report
author: Systems Performance Group
date: 2026-12-05
---

# Executive Overview

This technical report evaluates single-binary document rendering under
continuous integration constraints. Each section exercises paragraphs, multi-column
metric tables, fenced source listings, itemized findings, footnotes, and
mathematical formulas so that layout, line breaking, font subsetting, and PDF
stream compression all contribute measurably to runtime.


# Section 1: Subsystem Evaluation 1

## Architecture and Throughput

Batch worker pool 1 processes heterogeneous Markdown, HTML, and XML
payloads under fixed memory budgets. In steady state, queueing latency remains
bounded when service time variance stays small.[^note1]

The amortized processing cost across $N = 100$ documents follows the
weighted latency model

$$L_{1}(N) = \frac{1}{N} \sum_{k=1}^{N} \left(t_{\text{parse},k} + t_{\text{layout},k} + \frac{b_k}{3}\right)$$

where $t_{\text{parse},k}$ is parser wall time, $t_{\text{layout},k}$ is
pagination cost, and $b_k$ is encoded font subset overhead in kilobytes.

## Measured Telemetry

| Stage | Median (ms) | p95 (ms) | Peak RSS (MiB) | Output (KB) |
| --- | ---: | ---: | ---: | ---: |
| Parse AST | 3.88 | 4.80 | 12.7 | 17 |
| Layout blocks | 6.98 | 8.37 | 17.2 | 33 |
| Subset fonts | 2.79 | 3.72 | 18.4 | 46 |
| Emit PDF streams | 1.86 | 2.64 | 19.6 | 62 |

## Key Findings

- Worker 1 kept peak resident memory at 19.6 MiB without spawning child processes.
- Compressed object streams reduced output size by 23% compared with uncompressed content streams.
- Deterministic timestamps produced identical SHA-256 digests across repeated CI runs.

## Implementation Excerpt

```rust
pub struct StageBudget1 {
    pub max_bytes: usize,
    pub max_depth: usize,
}

impl StageBudget1 {
    pub fn check(&self, bytes: usize, depth: usize) -> bool {
        bytes <= self.max_bytes && depth <= self.max_depth
    }
}
```

[^note1]: Measured on local NVMe storage with warm filesystem cache for stage 1.


# Section 2: Subsystem Evaluation 2

## Architecture and Throughput

Batch worker pool 2 processes heterogeneous Markdown, HTML, and XML
payloads under fixed memory budgets. In steady state, queueing latency remains
bounded when service time variance stays small.[^note2]

The amortized processing cost across $N = 200$ documents follows the
weighted latency model

$$L_{2}(N) = \frac{1}{N} \sum_{k=1}^{N} \left(t_{\text{parse},k} + t_{\text{layout},k} + \frac{b_k}{4}\right)$$

where $t_{\text{parse},k}$ is parser wall time, $t_{\text{layout},k}$ is
pagination cost, and $b_k$ is encoded font subset overhead in kilobytes.

## Measured Telemetry

| Stage | Median (ms) | p95 (ms) | Peak RSS (MiB) | Output (KB) |
| --- | ---: | ---: | ---: | ---: |
| Parse AST | 4.65 | 5.77 | 13.7 | 20 |
| Layout blocks | 8.37 | 10.04 | 18.5 | 38 |
| Subset fonts | 3.35 | 4.46 | 19.7 | 50 |
| Emit PDF streams | 2.23 | 3.16 | 21.0 | 68 |

## Key Findings

- Worker 2 kept peak resident memory at 21.0 MiB without spawning child processes.
- Compressed object streams reduced output size by 24% compared with uncompressed content streams.
- Deterministic timestamps produced identical SHA-256 digests across repeated CI runs.

## Implementation Excerpt

```rust
pub struct StageBudget2 {
    pub max_bytes: usize,
    pub max_depth: usize,
}

impl StageBudget2 {
    pub fn check(&self, bytes: usize, depth: usize) -> bool {
        bytes <= self.max_bytes && depth <= self.max_depth
    }
}
```

[^note2]: Measured on local NVMe storage with warm filesystem cache for stage 2.


# Section 3: Subsystem Evaluation 3

## Architecture and Throughput

Batch worker pool 3 processes heterogeneous Markdown, HTML, and XML
payloads under fixed memory budgets. In steady state, queueing latency remains
bounded when service time variance stays small.[^note3]

The amortized processing cost across $N = 300$ documents follows the
weighted latency model

$$L_{3}(N) = \frac{1}{N} \sum_{k=1}^{N} \left(t_{\text{parse},k} + t_{\text{layout},k} + \frac{b_k}{5}\right)$$

where $t_{\text{parse},k}$ is parser wall time, $t_{\text{layout},k}$ is
pagination cost, and $b_k$ is encoded font subset overhead in kilobytes.

## Measured Telemetry

| Stage | Median (ms) | p95 (ms) | Peak RSS (MiB) | Output (KB) |
| --- | ---: | ---: | ---: | ---: |
| Parse AST | 5.43 | 6.73 | 14.6 | 23 |
| Layout blocks | 9.77 | 11.72 | 19.7 | 43 |
| Subset fonts | 3.91 | 5.21 | 21.1 | 54 |
| Emit PDF streams | 2.60 | 3.69 | 22.4 | 74 |

## Key Findings

- Worker 3 kept peak resident memory at 22.4 MiB without spawning child processes.
- Compressed object streams reduced output size by 25% compared with uncompressed content streams.
- Deterministic timestamps produced identical SHA-256 digests across repeated CI runs.

## Implementation Excerpt

```rust
pub struct StageBudget3 {
    pub max_bytes: usize,
    pub max_depth: usize,
}

impl StageBudget3 {
    pub fn check(&self, bytes: usize, depth: usize) -> bool {
        bytes <= self.max_bytes && depth <= self.max_depth
    }
}
```

[^note3]: Measured on local NVMe storage with warm filesystem cache for stage 3.


# Section 4: Subsystem Evaluation 4

## Architecture and Throughput

Batch worker pool 4 processes heterogeneous Markdown, HTML, and XML
payloads under fixed memory budgets. In steady state, queueing latency remains
bounded when service time variance stays small.[^note4]

The amortized processing cost across $N = 400$ documents follows the
weighted latency model

$$L_{4}(N) = \frac{1}{N} \sum_{k=1}^{N} \left(t_{\text{parse},k} + t_{\text{layout},k} + \frac{b_k}{6}\right)$$

where $t_{\text{parse},k}$ is parser wall time, $t_{\text{layout},k}$ is
pagination cost, and $b_k$ is encoded font subset overhead in kilobytes.

## Measured Telemetry

| Stage | Median (ms) | p95 (ms) | Peak RSS (MiB) | Output (KB) |
| --- | ---: | ---: | ---: | ---: |
| Parse AST | 6.20 | 7.69 | 15.5 | 26 |
| Layout blocks | 11.16 | 13.39 | 20.9 | 48 |
| Subset fonts | 4.46 | 5.95 | 22.4 | 58 |
| Emit PDF streams | 2.98 | 4.22 | 23.8 | 80 |

## Key Findings

- Worker 4 kept peak resident memory at 23.8 MiB without spawning child processes.
- Compressed object streams reduced output size by 26% compared with uncompressed content streams.
- Deterministic timestamps produced identical SHA-256 digests across repeated CI runs.

## Implementation Excerpt

```rust
pub struct StageBudget4 {
    pub max_bytes: usize,
    pub max_depth: usize,
}

impl StageBudget4 {
    pub fn check(&self, bytes: usize, depth: usize) -> bool {
        bytes <= self.max_bytes && depth <= self.max_depth
    }
}
```

[^note4]: Measured on local NVMe storage with warm filesystem cache for stage 4.


# Section 5: Subsystem Evaluation 5

## Architecture and Throughput

Batch worker pool 5 processes heterogeneous Markdown, HTML, and XML
payloads under fixed memory budgets. In steady state, queueing latency remains
bounded when service time variance stays small.[^note5]

The amortized processing cost across $N = 500$ documents follows the
weighted latency model

$$L_{5}(N) = \frac{1}{N} \sum_{k=1}^{N} \left(t_{\text{parse},k} + t_{\text{layout},k} + \frac{b_k}{7}\right)$$

where $t_{\text{parse},k}$ is parser wall time, $t_{\text{layout},k}$ is
pagination cost, and $b_k$ is encoded font subset overhead in kilobytes.

## Measured Telemetry

| Stage | Median (ms) | p95 (ms) | Peak RSS (MiB) | Output (KB) |
| --- | ---: | ---: | ---: | ---: |
| Parse AST | 6.97 | 8.65 | 16.4 | 29 |
| Layout blocks | 12.55 | 15.07 | 22.2 | 53 |
| Subset fonts | 5.02 | 6.70 | 23.7 | 62 |
| Emit PDF streams | 3.35 | 4.74 | 25.2 | 86 |

## Key Findings

- Worker 5 kept peak resident memory at 25.2 MiB without spawning child processes.
- Compressed object streams reduced output size by 27% compared with uncompressed content streams.
- Deterministic timestamps produced identical SHA-256 digests across repeated CI runs.

## Implementation Excerpt

```rust
pub struct StageBudget5 {
    pub max_bytes: usize,
    pub max_depth: usize,
}

impl StageBudget5 {
    pub fn check(&self, bytes: usize, depth: usize) -> bool {
        bytes <= self.max_bytes && depth <= self.max_depth
    }
}
```

[^note5]: Measured on local NVMe storage with warm filesystem cache for stage 5.


# Section 6: Subsystem Evaluation 6

## Architecture and Throughput

Batch worker pool 6 processes heterogeneous Markdown, HTML, and XML
payloads under fixed memory budgets. In steady state, queueing latency remains
bounded when service time variance stays small.[^note6]

The amortized processing cost across $N = 600$ documents follows the
weighted latency model

$$L_{6}(N) = \frac{1}{N} \sum_{k=1}^{N} \left(t_{\text{parse},k} + t_{\text{layout},k} + \frac{b_k}{8}\right)$$

where $t_{\text{parse},k}$ is parser wall time, $t_{\text{layout},k}$ is
pagination cost, and $b_k$ is encoded font subset overhead in kilobytes.

## Measured Telemetry

| Stage | Median (ms) | p95 (ms) | Peak RSS (MiB) | Output (KB) |
| --- | ---: | ---: | ---: | ---: |
| Parse AST | 7.75 | 9.61 | 17.3 | 32 |
| Layout blocks | 13.95 | 16.74 | 23.4 | 58 |
| Subset fonts | 5.58 | 7.44 | 25.0 | 66 |
| Emit PDF streams | 3.72 | 5.27 | 26.6 | 92 |

## Key Findings

- Worker 6 kept peak resident memory at 26.6 MiB without spawning child processes.
- Compressed object streams reduced output size by 28% compared with uncompressed content streams.
- Deterministic timestamps produced identical SHA-256 digests across repeated CI runs.

## Implementation Excerpt

```rust
pub struct StageBudget6 {
    pub max_bytes: usize,
    pub max_depth: usize,
}

impl StageBudget6 {
    pub fn check(&self, bytes: usize, depth: usize) -> bool {
        bytes <= self.max_bytes && depth <= self.max_depth
    }
}
```

[^note6]: Measured on local NVMe storage with warm filesystem cache for stage 6.


# Section 7: Subsystem Evaluation 7

## Architecture and Throughput

Batch worker pool 7 processes heterogeneous Markdown, HTML, and XML
payloads under fixed memory budgets. In steady state, queueing latency remains
bounded when service time variance stays small.[^note7]

The amortized processing cost across $N = 700$ documents follows the
weighted latency model

$$L_{7}(N) = \frac{1}{N} \sum_{k=1}^{N} \left(t_{\text{parse},k} + t_{\text{layout},k} + \frac{b_k}{9}\right)$$

where $t_{\text{parse},k}$ is parser wall time, $t_{\text{layout},k}$ is
pagination cost, and $b_k$ is encoded font subset overhead in kilobytes.

## Measured Telemetry

| Stage | Median (ms) | p95 (ms) | Peak RSS (MiB) | Output (KB) |
| --- | ---: | ---: | ---: | ---: |
| Parse AST | 8.53 | 10.57 | 18.2 | 35 |
| Layout blocks | 15.35 | 18.41 | 24.6 | 63 |
| Subset fonts | 6.14 | 8.18 | 26.3 | 70 |
| Emit PDF streams | 4.09 | 5.80 | 28.0 | 98 |

## Key Findings

- Worker 7 kept peak resident memory at 28.0 MiB without spawning child processes.
- Compressed object streams reduced output size by 29% compared with uncompressed content streams.
- Deterministic timestamps produced identical SHA-256 digests across repeated CI runs.

## Implementation Excerpt

```rust
pub struct StageBudget7 {
    pub max_bytes: usize,
    pub max_depth: usize,
}

impl StageBudget7 {
    pub fn check(&self, bytes: usize, depth: usize) -> bool {
        bytes <= self.max_bytes && depth <= self.max_depth
    }
}
```

[^note7]: Measured on local NVMe storage with warm filesystem cache for stage 7.


# Section 8: Subsystem Evaluation 8

## Architecture and Throughput

Batch worker pool 8 processes heterogeneous Markdown, HTML, and XML
payloads under fixed memory budgets. In steady state, queueing latency remains
bounded when service time variance stays small.[^note8]

The amortized processing cost across $N = 800$ documents follows the
weighted latency model

$$L_{8}(N) = \frac{1}{N} \sum_{k=1}^{N} \left(t_{\text{parse},k} + t_{\text{layout},k} + \frac{b_k}{10}\right)$$

where $t_{\text{parse},k}$ is parser wall time, $t_{\text{layout},k}$ is
pagination cost, and $b_k$ is encoded font subset overhead in kilobytes.

## Measured Telemetry

| Stage | Median (ms) | p95 (ms) | Peak RSS (MiB) | Output (KB) |
| --- | ---: | ---: | ---: | ---: |
| Parse AST | 9.30 | 11.53 | 19.1 | 38 |
| Layout blocks | 16.74 | 20.09 | 25.9 | 68 |
| Subset fonts | 6.70 | 8.93 | 27.6 | 74 |
| Emit PDF streams | 4.46 | 6.32 | 29.4 | 104 |

## Key Findings

- Worker 8 kept peak resident memory at 29.4 MiB without spawning child processes.
- Compressed object streams reduced output size by 30% compared with uncompressed content streams.
- Deterministic timestamps produced identical SHA-256 digests across repeated CI runs.

## Implementation Excerpt

```rust
pub struct StageBudget8 {
    pub max_bytes: usize,
    pub max_depth: usize,
}

impl StageBudget8 {
    pub fn check(&self, bytes: usize, depth: usize) -> bool {
        bytes <= self.max_bytes && depth <= self.max_depth
    }
}
```

[^note8]: Measured on local NVMe storage with warm filesystem cache for stage 8.
