---
title: What is inside the bundled restic (licences)
status: current
last_reviewed: 2026-12-01
applies_to: [scripts/fetch-restic.sh, deny.toml]
---

# What is inside the bundled restic (licences)

fotela ships with the official release of restic 0.20.0 (`scripts/fetch-restic.sh`, pinned by SHA-256). It runs as a separate program and is not linked into fotela, so `deny.toml` did not change. restic itself is BSD-2-Clause.

- How the list was made: every executable carries Go's build information. `scripts/restic/collect-licences.py` reads all the modules (90 in all) from the executables of the five targets, fetches each module's archive from `proxy.golang.org`, checks each one against the checksum recorded in the executable, and then collects the licences and notices inside. The full text is in `scripts/restic/LICENCES.txt`, which ships in `fotela-backup/licenses/`. The licence in the table is the one at the root of each module, recognised by its text; the licences in subfolders are in the full text too.
- **One is not a permissive licence: `github.com/hashicorp/golang-lru/v2` 2.0.7, MPL-2.0** (restic's own code uses it, so it cannot be removed). It is not modified, the full licence text ships with it, and `MANIFEST.txt` says where its source is. **The user agreed on 2026-12-01.** All the others are MIT, BSD or Apache-2.0.
- The signatures of the release archives were not checked (2026-12-01; the safety hook does not allow fetching the `.asc`); only the checksums were checked.
- When restic's version changes, run that script again and look at this table again; a new licence is decided by the user.

| Module | Version | Licence | Only in |
| --- | --- | --- | --- |
| cloud.google.com/go | v0.123.0 | Apache-2.0 |  |
| cloud.google.com/go/auth | v0.24.1-0.20261001053825-dbc26066f70a | Apache-2.0 |  |
| cloud.google.com/go/auth/oauth2adapt | v0.3.1 | Apache-2.0 |  |
| cloud.google.com/go/compute/metadata | v0.10.0 | Apache-2.0 |  |
| cloud.google.com/go/iam | v1.14.0 | Apache-2.0 |  |
| cloud.google.com/go/monitoring | v1.30.0 | Apache-2.0 |  |
| cloud.google.com/go/storage | v1.69.0 | Apache-2.0 |  |
| github.com/Azure/azure-sdk-for-go/sdk/azcore | v1.23.1 | MIT |  |
| github.com/Azure/azure-sdk-for-go/sdk/azidentity | v1.14.1 | MIT |  |
| github.com/Azure/azure-sdk-for-go/sdk/internal | v1.12.0 | MIT |  |
| github.com/Azure/azure-sdk-for-go/sdk/storage/azblob | v1.8.1 | MIT |  |
| github.com/AzureAD/microsoft-authentication-library-for-go | v1.8.0 | MIT |  |
| github.com/Backblaze/blazer | v0.9.0 | Apache-2.0 |  |
| github.com/GoogleCloudPlatform/opentelemetry-operations-go/detectors/gcp | v1.35.0 | Apache-2.0 |  |
| github.com/GoogleCloudPlatform/opentelemetry-operations-go/exporter/metric | v0.57.0 | Apache-2.0 |  |
| github.com/GoogleCloudPlatform/opentelemetry-operations-go/internal/resourcemapping | v0.57.0 | Apache-2.0 |  |
| github.com/Microsoft/go-winio | v0.6.2 | MIT | windows_amd64 |
| github.com/ProtonMail/go-crypto | v1.5.2 | BSD-3-Clause |  |
| github.com/anacrolix/fuse | v0.3.1 | BSD-3-Clause | darwin_amd64, darwin_arm64, linux_amd64, linux_arm64 |
| github.com/apache/arrow-go/v18 | v18.7.0 | Apache-2.0, BSD-3-Clause |  |
| github.com/cenkalti/backoff/v4 | v4.3.0 | MIT |  |
| github.com/cespare/xxhash/v2 | v2.3.0 | MIT |  |
| github.com/cloudflare/circl | v1.6.3 | BSD-3-Clause |  |
| github.com/cpuguy83/go-md2man/v2 | v2.0.6 | MIT |  |
| github.com/dustin/go-humanize | v1.0.1 | MIT |  |
| github.com/elithrar/simple-scrypt | v1.4.1 | MIT |  |
| github.com/felixge/httpsnoop | v1.1.0 | MIT |  |
| github.com/go-logr/logr | v1.4.4 | Apache-2.0 |  |
| github.com/go-logr/stdr | v1.2.2 | Apache-2.0 |  |
| github.com/go-ole/go-ole | v1.3.0 | MIT | windows_amd64 |
| github.com/goccy/go-json | v0.10.6 | MIT |  |
| github.com/golang-jwt/jwt/v5 | v5.3.1 | MIT |  |
| github.com/google/flatbuffers | v25.12.19+incompatible | Apache-2.0 |  |
| github.com/google/s2a-go | v0.1.11 | Apache-2.0 |  |
| github.com/google/uuid | v1.6.0 | BSD-3-Clause |  |
| github.com/googleapis/enterprise-certificate-proxy | v0.3.25 | Apache-2.0 |  |
| github.com/googleapis/gax-go/v2 | v2.27.0 | BSD-3-Clause |  |
| github.com/hashicorp/golang-lru/v2 | v2.0.7 | MPL-2.0 |  |
| github.com/inconshreveable/mousetrap | v1.1.0 | Apache-2.0 | windows_amd64 |
| github.com/klauspost/compress | v1.20.3 | Apache-2.0, BSD-3-Clause, MIT |  |
| github.com/klauspost/cpuid/v2 | v2.4.0 | MIT |  |
| github.com/klauspost/crc32 | v1.3.0 | BSD-3-Clause |  |
| github.com/kr/fs | v0.1.0 | BSD-3-Clause |  |
| github.com/kylelemons/godebug | v1.1.0 | Apache-2.0 |  |
| github.com/minio/crc64nvme | v1.1.1 | Apache-2.0 |  |
| github.com/minio/md5-simd | v1.1.2 | Apache-2.0, BSD-3-Clause |  |
| github.com/minio/minio-go/v7 | v7.4.1 | Apache-2.0 |  |
| github.com/ncw/swift/v2 | v2.0.5 | MIT |  |
| github.com/peterbourgon/unixtransport | v0.0.7 | Apache-2.0 |  |
| github.com/philhofer/fwd | v1.2.0 | MIT |  |
| github.com/pierrec/lz4/v4 | v4.1.28 | BSD-3-Clause |  |
| github.com/pkg/browser | v0.0.0-20240102092130-5ac0b6a4141c | BSD-2-Clause |  |
| github.com/pkg/errors | v0.9.1 | BSD-2-Clause |  |
| github.com/pkg/sftp | v1.13.11 | BSD-2-Clause |  |
| github.com/pkg/xattr | v0.4.12 | BSD-2-Clause | darwin_amd64, darwin_arm64, linux_amd64, linux_arm64 |
| github.com/restic/chunker | v0.5.0 | BSD-2-Clause |  |
| github.com/rs/xid | v1.6.0 | MIT |  |
| github.com/russross/blackfriday/v2 | v2.1.0 | BSD-2-Clause |  |
| github.com/spf13/cobra | v1.10.2 | Apache-2.0 |  |
| github.com/spf13/pflag | v1.0.10 | BSD-3-Clause |  |
| github.com/tinylib/msgp | v1.6.4 | MIT |  |
| github.com/zeebo/xxh3 | v1.1.0 | BSD-2-Clause |  |
| go.opentelemetry.io/auto/sdk | v1.2.1 | Apache-2.0 |  |
| go.opentelemetry.io/contrib/detectors/gcp | v1.45.0 | Apache-2.0, BSD-3-Clause |  |
| go.opentelemetry.io/contrib/instrumentation/google.golang.org/grpc/otelgrpc | v0.68.0 | Apache-2.0, BSD-3-Clause |  |
| go.opentelemetry.io/contrib/instrumentation/net/http/otelhttp | v0.69.0 | Apache-2.0, BSD-3-Clause |  |
| go.opentelemetry.io/otel | v1.47.0 | Apache-2.0, BSD-3-Clause |  |
| go.opentelemetry.io/otel/log | v1.47.0 | Apache-2.0, BSD-3-Clause |  |
| go.opentelemetry.io/otel/metric | v1.47.0 | Apache-2.0, BSD-3-Clause |  |
| go.opentelemetry.io/otel/sdk | v1.47.0 | Apache-2.0, BSD-3-Clause |  |
| go.opentelemetry.io/otel/sdk/metric | v1.47.0 | Apache-2.0, BSD-3-Clause |  |
| go.opentelemetry.io/otel/trace | v1.47.0 | Apache-2.0, BSD-3-Clause |  |
| go.uber.org/automaxprocs | v1.6.0 | MIT |  |
| go.yaml.in/yaml/v3 | v3.0.5 | Apache-2.0, MIT |  |
| golang.org/x/crypto | v0.58.0 | BSD-3-Clause |  |
| golang.org/x/exp | v0.0.0-20260813180055-c1d0aacb2297 | BSD-3-Clause |  |
| golang.org/x/net | v0.62.0 | BSD-3-Clause |  |
| golang.org/x/oauth2 | v0.38.0 | BSD-3-Clause |  |
| golang.org/x/sync | v0.25.0 | BSD-3-Clause |  |
| golang.org/x/sys | v0.49.0 | BSD-3-Clause |  |
| golang.org/x/term | v0.47.0 | BSD-3-Clause |  |
| golang.org/x/text | v0.43.0 | BSD-3-Clause |  |
| golang.org/x/time | v0.16.0 | BSD-3-Clause |  |
| google.golang.org/api | v0.313.0 | BSD-3-Clause |  |
| google.golang.org/genproto | v0.0.0-20261012220534-4341edf3f941 | Apache-2.0 |  |
| google.golang.org/genproto/googleapis/api | v0.0.0-20261012220534-4341edf3f941 | Apache-2.0 |  |
| google.golang.org/genproto/googleapis/rpc | v0.0.0-20261104224025-d1e00e9f33ab | Apache-2.0 |  |
| google.golang.org/grpc | v1.85.0 | Apache-2.0 |  |
| google.golang.org/protobuf | v1.36.12 | BSD-3-Clause |  |
| gopkg.in/ini.v1 | v1.67.3 | Apache-2.0 |  |
| restic | 0.20.0 | BSD-2-Clause |  |
| the Go standard library and runtime | go1.27.4 | BSD-3-Clause |  |
