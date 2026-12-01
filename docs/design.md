# fotela 设计文档 v0.2（P0 已实现）

- 对应计划：`../photo-library-plan.md` v1.4。"为什么这么做"在计划里，本文只引用决策编号（D1–D18），不重复论证。
- 本文回答"具体怎么做"：全系统架构给到轮廓，P0 给到可以直接动手实现的细节，并写明 P0 之后不能再改的接口与格式。
- 状态：P0 的代码已按本文实现，真实照片只验收了一小批（第 15 节）。实现过程中对 v0.1 的调整列在 0.1 节，未完成的事列在第 15 节。P1 的第一个切片（只读时间线）已实现，见第 16 节；`serve` 自 2026-11-27 起能写日志（第 22 节）；账号、登录和按库的授权 2026-11-28 做了（第 27 节）；P1 的其余部分及之后的章节仍是轮廓。

---

## 0. 前提与假设

以下八项在 2026-11-25 全部得到确认。依赖它们的章节标了〔A*n*〕。

| 编号 | 假设 | 来源 | 影响章节 |
|---|---|---|---|
| A1 | 明文模式的磁盘布局是按年月的目录树，文件名由程序生成 | D12 | 3、5 |
| A2 | 模式是实例级的，`init` 时选定，不可原地切换 | D1 | 2、4 |
| A3 | 明文模式支持只读外部库 | D14 | 4 |
| A4 | 加密模式用 SQLCipher，放在 cargo 特性后面 | D13 | 7、附录 A |
| A5 | 加密模式每次启动手动解锁，口令不落盘 | D8 | 附录 A |
| A6 | 推到远端的备份默认加密 | D11 | 10 |
| A7 | 去重范围是库内 | 计划 3.3 | 3、6 |
| A8 | LGPL 依赖走动态库和辅助进程 | D16 | 9 |

本文相对计划 v1.3 **改了三处**，已同步回计划：

1. 数据库从"按库分文件"改回**单个数据库文件**。理由见 7.1。
2. 读不出拍摄时间的文件，文件名只用内容哈希，不用导入时间。理由见 5.2。
3. 加密容器的 nonce 布局改成与现成的 STREAM 实现一致。见附录 A.2。

### 0.1 P0 实现中对 v0.1 的调整

写代码时发现 v0.1 有几处要改或要补。属于磁盘格式的（前五条）随 P0 一起定死。

| # | 调整 | 原因 | 章节 |
|---|---|---|---|
| 1 | sidecar 的键保留原图的完整文件名：`x.heic` 对应 `x.heic.json` | v0.1 去掉了扩展名，同一秒、同哈希前缀、不同类型的两个文件会共用一个 sidecar | 4.4、5.1 |
| 2 | sidecar 里没有的值**省略**，不写 `null`；不认识的顶层键原样保留 | 字节稳定要有明确规则；保留未知键是为了旧版本重写 sidecar 时不丢新版本的数据 | 5.3 |
| 3 | 经纬度存到 1e-7 度，海拔存到 0.1 米 | 同上，浮点数要有确定的写法 | 5.3 |
| 4 | `field.set` 能改的字段定为四个：`title`、`description`、`captured`、`gps`，值的形状固定 | v0.1 没写 | 5.4 |
| 5 | 哈希前缀的加长序列定为 8、12、16、24、32、64 位（无日期的从 12 位起） | v0.1 只写到 16 位 | 5.2 |
| 6 | **检查点没有实现**，重建一律从头重放日志 | 实测 10 万个资产加 100 万条记录的重建 28.1 秒（2026-11-27），在 8.2 的一分钟之内，检查点不值得它带来的第二条入库路径。重建超过一分钟时再考虑 | 5.4、8.2 |
| 7 | 日志追加**没有做合并刷盘**，一条操作一次刷盘 | P0 只有命令行，没有并发写入方。P1 的服务端再做 | 6.5 |
| 8 | 存储接口的方法签名有调整 | 定位符是库内的，所以读、删都要带库；另加了"补回"和"清理暂存" | 4.3、4.4 |
| 9 | P0 只导入一份明确的类型清单；TIFF 和各家 RAW 先跳过并在报告里列出 | 这些格式靠文件头分不清彼此，起错的扩展名会永久留在路径里 | 5.2 |
| 10 | 视频里带时区的拍摄时间由本项目自己解析 | 所用的元数据库在 ffmpeg 写出的文件上读不出这个字段，只给出 UTC 的容器时间 | 5.2、9 |
| 11 | `verify` 把"下次启动会自动修好"的状态报成警告而不是错误 | 否则崩溃后、恢复前跑 `verify` 会把正常的中间状态报成数据损坏 | 8.1 |
| 12 | 数据库多一张别名表；幂等编号表按库分 | 合并存根要有地方落；序号是库内的 | 7.2 |
| 13 | `status` 不显示"上次校验结果" | `verify` 是只读的，没有地方记 | 8 |

---

## 1. 目标与不做的事

**P0 的目标**（计划第 4 节）：导入 1 万张真实照片；删掉数据库后能从磁盘完整重建；`verify` 零错误；不启动本程序也能按年月找到并打开任意一张原图。

**P0 不做**：HTTP 服务、缩略图、账号（2026-11-28 做了，见第 27 节）、分享、ML、加密实现、外部库、监视目录（监视目录 2026-11-28 做了，见第 26 节）。但这些功能要用到的**接口和磁盘格式在 P0 定死**，见第 11 节。

**全局不做**：E2EE、原生客户端、双向同步、把对象存储当主存储。

---

## 2. 总体架构

```
              ┌────────────────────────────────────────────┐
              │ fotela（单一可执行文件）                    │
              │                                            │
  CLI ───────▶│  命令层     import / verify / rebuild / …  │
  HTTP(P1) ──▶│  API 层     axum（P1 起）                  │
              │      │                                     │
              │      ▼                                     │
              │  核心层     导入管线 · 日志 · 重建 · 校验  │
              │      │            │             │          │
              │      ▼            ▼             ▼          │
              │  媒体层       存储层          索引层       │
              │  类型嗅探     BlobStore       SQLite       │
              │  EXIF 抽取    MetaStore       （缓存）     │
              └──────────────────┬─────────────────────────┘
                                 ▼
        磁盘：originals/ + meta/（真相）   db/ + derived/（缓存）
```

**三条贯穿全系统的规则**

1. **真相只有两处**：原图文件，和 `meta/` 下的文件。数据库和 `derived/` 任何时候都可以整个删掉。
2. **上层不碰路径**。核心层只通过存储层接口读写，拿到的是不透明的定位符（4.2）。这是明文、加密、外部库三种存储能共用一套上层代码的前提。
3. **写入顺序固定**：先真相文件，后数据库。任何崩溃点留下的状态，要么可以被自动修复，要么被 `verify` 报出来（第 6 节）。

### 2.1 Crate 划分

| crate | 职责 | 依赖方向 |
|---|---|---|
| `fotela-protocol` | 所有落盘格式和对外数据结构：ID、sidecar、日志记录、版本号。不做任何 IO | 无内部依赖。按 D7 独立发布 |
| `fotela-store` | `BlobStore` / `MetaStore` 接口，明文实现（P0），加密实现（P5），外部库实现（P1） | protocol |
| `fotela-media` | 类型嗅探、EXIF 与视频元数据抽取；P1 起加解码与缩放 | protocol |
| `fotela-index` | SQLite schema、迁移、查询 | protocol |
| `fotela-core` | 导入管线、日志追加与重放、重建、校验、GC | 以上全部 |
| `fotela` | 可执行文件：CLI，P1 起加 HTTP 服务 | core |
| `fotela-raw` | RAW 解码辅助进程（D16）；2026-11-25 已做，只有程序没有库，依赖 `rawler` 和 `image`，不依赖 `protocol`（第 18 节） | 无（不依赖本工程的 crate） |

可执行文件叫 `fotela`，crate 前缀 `fotela-`（计划 D18）。

### 2.2 并发模型

- 存储层和索引层是**阻塞接口**。P1 的 axum 处理函数通过阻塞线程池调用它们，不在异步运行时里直接做文件 IO。
- 数据库：WAL 模式，**一个写连接**加一个只读连接池。所有写操作经过同一个写入线程排队，这样 SQLite 的写锁竞争在进程内就消化掉了（对应风险 5）。
- 导入管线（P0 的实际做法）：目录遍历后按批处理。每一批先由 N 个工作线程并行做暂存、哈希和元数据抽取，再由调用线程按固定顺序做落盘和数据库写入。同一时刻只有一批文件在处理，内存占用与图库大小无关。
- P0 是命令行，一个进程一把数据目录锁：写命令拿独占锁，`verify` / `status` 拿共享锁。上面关于连接池和写入线程的两条到 P1 才有意义；写入线程 2026-11-27 已有（第 22 节），只读这边目前是一个连接而不是连接池。

---

## 3. 标识符

P0 定死，之后不能改。

| 名称 | 是什么 | 格式 | 存在哪 | 谁引用它 |
|---|---|---|---|---|
| `instance_id` | 一个数据目录 | ULID | `instance.json` | 备份 manifest |
| `library_id` | 一个库 | ULID | `meta/<slug>/library.json` | 所有库内数据 |
| `slug` | 库的目录名 | `[a-z0-9-]{1,32}`，建库后不可改 | 同上 | 仅磁盘路径 |
| `asset_id` | 一个资产（用户眼里的"一张照片"） | ULID，首次导入时生成 | sidecar | 相册、标签、分享、日志里的所有操作 |
| `content_hash` | 一个 blob 的明文内容 | BLAKE3-256，64 位十六进制 | sidecar | 去重、校验 |
| `blob_id` | 加密模式下的文件名 | 带密钥的 BLAKE3，见附录 A | 仅加密模式的路径 | 仅存储层内部 |
| 定位符 | 存储层找到一个 blob 的凭据 | 不透明字符串，见 4.2 | sidecar | 核心层原样传递 |

**为什么 `asset_id` 不直接用 `content_hash`**

- 一个资产可以有多个 blob（Live Photo 是一张图加一段视频，RAW+JPEG 是两个文件）。
- 相册和分享要引用一个稳定的东西。`asset_id` 写在 sidecar 里，重建数据库后不变；若每次重建重新生成，日志里的所有引用都会失效。

**ULID 的时间部分用导入时间**，不是拍摄时间。它只保证唯一和大致有序，不承载业务含义。

**资产与 blob 的关系**〔A7〕

- 资产有 1 到 n 个 blob，每个带一个角色：`primary`、`live_video`、`raw`、`edited`。
- 库内 `content_hash` 唯一。同一个文件再次导入到同一个库，不产生新 blob，也不产生新资产（6.3）。

---

## 4. 存储层接口

### 4.1 三种实现要满足的共同约束

| | 明文（P0） | 加密（P5） | 外部库（P1）〔A3〕 |
|---|---|---|---|
| 写入 | 支持 | 支持 | 不支持，返回 `Unsupported` |
| 文件名由谁定 | 存储层按 5.2 的规则生成 | 带密钥的哈希 | 用户原有的路径 |
| 读 | 直接读文件 | 解密流 | 直接读文件 |
| 范围读 | 文件偏移 | 按块解密 | 文件偏移 |
| 枚举 | 遍历目录 | 遍历目录 | 遍历用户目录 |
| 删除 | 删文件 | 删文件 | 不支持（界面上的删除是隐藏，见计划 3.16） |

### 4.2 定位符

定位符是存储层发给上层的一个字符串，上层只做三件事：存进 sidecar、存进数据库、原样传回存储层。**上层不解析它，也不拼接它。**

内部形式（仅存储层知道）：

| 实现 | 形式 | 例 |
|---|---|---|
| 明文 | `p:` + 库内相对路径 | `p:2019/06/20190612-083100-ab12cd34.heic` |
| 加密 | `e:` + blob_id | `e:9f3c…` |
| 外部库 | `x:` + 根目录编号 + `:` + 相对路径 | `x:1:Trips/2019/IMG_1234.HEIC` |

相对路径一律用 `/`，UTF-8。明文库的路径是 fotela 自己起的名字，只有 ASCII；**外部库的相对路径照文件系统给的原样记，不做 NFC 归一化**（2026-11-27 改，用户确认；原文写的是"NFC 归一化"）：定位符要能把同一个文件再打开，在 Linux 上归一化之后的名字是另一个文件。外部库的根目录绝对路径记在 `library.json` 的 `external_root` 里，换机器后只改那一处；根目录编号现在恒为 `1`。

### 4.3 BlobStore

写入分两步，因为文件名取决于内容（拍摄时间要解析文件才知道）：

```rust
pub trait BlobStore: Send + Sync {
    /// 第一步：把源数据流式写进暂存区，同时算出 content_hash。
    /// 暂存区与最终位置在同一个文件系统上。
    fn stage(&self, lib: &LibraryId, src: &mut dyn Read) -> Result<Staged>;

    /// 读回暂存的数据，用于嗅探类型和抽取元数据。
    fn open_staged(&self, staged: &Staged) -> Result<Box<dyn BlobRead>>;   // BlobRead: Read + Seek

    /// 把一批暂存文件的内容刷到盘上。必须在 commit 之前调用，见 6.2。
    fn sync_staged(&self, staged: &[&Staged]) -> Result<()>;

    /// 第二步：给暂存的数据定名并移到最终位置。原子操作，不覆盖已有文件。
    /// 目标已存在时的处理见下文"重名"。
    fn commit(&self, lib: &LibraryId, staged: Staged, name: &NameHint) -> Result<Committed>;

    /// 把暂存的数据放回一个以前发出过的定位符，覆盖那里现有的东西。
    /// 只用于补回丢失或损坏的 blob（6.2 的 2b）。
    fn restore(&self, lib: &LibraryId, staged: Staged, loc: &Locator) -> Result<()>;

    /// 放弃暂存。Staged 被丢弃时也会自动清理。
    fn discard(&self, staged: Staged) -> Result<()>;

    fn open(&self, lib: &LibraryId, loc: &Locator) -> Result<Box<dyn BlobRead>>;
    fn stat(&self, lib: &LibraryId, loc: &Locator) -> Result<Option<BlobStat>>;   // None 表示不存在
    fn delete(&self, lib: &LibraryId, loc: &Locator) -> Result<()>;               // 已不存在不算错
    fn list(&self, lib: &LibraryId) -> Result<Box<dyn Iterator<Item = Result<Locator>> + '_>>;

    /// 把上次调用以来新增或删除的目录项刷到盘上。导入管线按批调用，见 6.2。
    fn sync_dirs(&self, lib: &LibraryId) -> Result<()>;

    /// 清掉中断的写入留在暂存区里的东西。写入方启动时调用一次。
    fn clear_staging(&self, lib: &LibraryId) -> Result<()>;

    fn capabilities(&self, lib: &LibraryId) -> Capabilities;         // 这个库可写、可删吗（外部库都不行）
}

pub struct NameHint {
    pub captured: Option<LocalDateTime>,   // 见 5.2，None 表示进 undated/
    pub ext: &'static str,                 // 由类型嗅探决定的规范扩展名
    pub stem_of: Option<Locator>,          // Live Photo 的视频：与主图同名
}
```

- `Staged` 暴露 `content_hash()` 和 `len()`，内容经 `open_staged` 读回。加密实现里暂存区已是密文，`open_staged` 返回解密流；上层感觉不到区别。
- `commit` 的"不覆盖"在 P0 用标准库就够：先建硬链接（目标已存在会失败），再删暂存文件。文件系统不支持硬链接时（exFAT、部分网络盘）退回"先查后改名"，因为同一时刻只有一个写入方，这样做没有竞争。
- 加密实现忽略 `NameHint` 里的日期，只用带密钥的哈希定名。
- **重名**：`commit` 发现目标路径已有文件时，读出那个文件并算它的内容哈希。
  - 与暂存文件相同 → 返回 `AlreadyPresent` 和已有定位符，丢弃暂存。
  - 不同，且这是主 blob → 真的撞了哈希前缀，按 5.2 第 3 条加长前缀重试。
  - 不同，且这是借用主图文件名的非主 blob → 在主干后追加自己的哈希前缀重试，同样逐级加长。
- 因为内容先落盘、后改名（6.2），最终路径上不会出现写了一半的文件，所以"已有文件内容不同"只可能是真的重名。

### 4.4 MetaStore

```rust
pub trait MetaStore: Send + Sync {
    // sidecar：键在资产创建时确定，之后不变。写入是原子的（临时文件 + fsync + 改名）。
    fn sidecar_key(&self, primary: &Locator, asset: &AssetId) -> SidecarKey;
    fn put_sidecar(&self, lib: &LibraryId, key: &SidecarKey, bytes: &[u8]) -> Result<()>;
    fn get_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<Option<Vec<u8>>>;
    fn delete_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<()>;
    fn list_sidecars(&self, lib: &LibraryId) -> Result<Box<dyn Iterator<Item = Result<SidecarKey>> + '_>>;   // 按键排序

    // 日志：只追加。序号由位置决定：第 n 条追加的记录序号就是 n。
    /// 截掉崩溃留下的残尾，清掉临时文件。只有写入方在启动时调用。返回截掉的字节数。
    fn journal_recover(&self, lib: &LibraryId) -> Result<u64>;
    fn journal_info(&self, lib: &LibraryId) -> Result<JournalInfo>;      // 末尾序号、各段、当前段大小
    /// 返回时记录已落盘。返回写入的最后一条的序号。
    fn journal_append(&self, lib: &LibraryId, records: &[Vec<u8>]) -> Result<u64>;
    /// 序号不小于 from_seq 的记录。当前段末尾的残行不返回。
    fn journal_read(&self, lib: &LibraryId, from_seq: u64) -> Result<Box<dyn Iterator<Item = Result<JournalEntry>> + '_>>;
    fn journal_seal_segment(&self, lib: &LibraryId) -> Result<()>;       // 空段不封

    // 库描述、实例描述、导入标记等：整文件原子读写。
    fn put_doc(&self, scope: &DocScope, name: &str, bytes: &[u8]) -> Result<()>;
    fn get_doc(&self, scope: &DocScope, name: &str) -> Result<Option<Vec<u8>>>;
    fn delete_doc(&self, scope: &DocScope, name: &str) -> Result<()>;
}
```

段头由存储层自己写（格式在 5.4，定义在 `fotela-protocol`），上层只管记录。

`SidecarKey` 和定位符一样对上层不透明，由存储层在资产创建时给出，**之后永不改变**：

| 实现 | sidecar 放在哪 |
|---|---|
| 明文 | 创建时主 blob 路径的镜像，文件名完整保留：`2019/06/x.heic` → `meta/<slug>/assets/2019/06/x.heic.json` |
| 加密 | 按主 blob 的 blob_id |
| 外部库 | 按 `asset_id`：`meta/<slug>/assets/by-id/<asset_id>.json`。用户会改名和移动文件，所以不能跟着路径走 |

**外部库的 sidecar 放在本程序自己的 `meta/` 下，不往用户目录里写任何东西。**

---

## 5. 磁盘格式（明文模式）〔A1〕

### 5.1 数据目录

```
<data>/
  instance.json                 实例描述：instance_id、mode、format_version、创建时间
  config.toml                   用户可改的配置（P0 没有可配置项，只有说明）
  backup.json                   备份到哪（有的话），见第 34 节；从不备份
  LOCK                          进程锁：写命令独占，verify / status 共享
  originals/<slug>/
    2019/06/20190612-083100-ab12cd34.heic
    2019/06/20190612-083100-ab12cd34.mov      Live Photo 的视频，与主图同名
    undated/7f3a9c0e11d2.png
    .staging/                   暂存区
  meta/<slug>/
    library.json                library_id、slug、显示名、外部库根目录
    assets/2019/06/20190612-083100-ab12cd34.heic.json
    journal/seg-000000000001.jsonl
    .importing                  导入进行中的标记，见 6.4
    .merging                    合并进行中的标记，记着是哪几对，见第 23 节
  meta/system/accounts.json     账号和按库的授权，见第 27 节（分享待做）
  meta/audit/                   P1：审计日志
  db/index.db                   缓存
  derived/<slug>/               P1：缩略图；P4：向量。缓存
```

`instance.json` 里的 `format_version` 是整个磁盘格式的版本。程序启动时遇到比自己新的版本直接拒绝启动，不尝试读。

### 5.2 原图的命名规则

`<年>/<月>/<YYYYMMDD>-<HHMMSS>-<hash8>.<ext>`

**同一个文件无论何时、从哪里导入，得到的路径必须相同。** 所以规则只依赖文件内容：

1. **时间取文件里记录的本地墙上时间**，不做任何时区换算：
   - 照片：EXIF `DateTimeOriginal`；没有则 `DateTimeDigitized`。
   - 视频：有 Apple 的 `com.apple.quicktime.creationdate`（带时区）就取它的本地时间；否则用容器里的创建时间，那是 UTC，原样使用，偏移记为 0；容器时间为零值（1904 年）的视为没有。
2. **读不出时间的进 `undated/`**，文件名是 `<hash12>.<ext>`。不用导入时间，也不用文件系统的修改时间：这两样换一次拷贝方式就变了，会破坏上面那条性质。
3. `hash8` 是 `content_hash` 的前 8 位十六进制。同一秒内前 8 位还相同、内容却不同时，依次加长到 12、16、24、32、64 位。
4. `ext` 由类型嗅探（文件内容）决定，小写规范形式，不看也不照抄源文件的扩展名。P0 导入的类型：`jpg`、`png`、`gif`、`webp`、`heic`、`heif`、`avif`、`dng`、`mov`、`mp4`、`m4v`、`3gp`、`mkv`、`webm`、`avi`。**TIFF 和 DNG 以外的 RAW 在 P0 跳过**，导入报告里逐个列出：它们大多共用 TIFF 的文件头，分不清就会起错扩展名，而路径一经确定不能改。认不出的文件同样跳过并列出。
5. **多 blob 资产**：只有在同一次导入里就配成对的非主 blob，才借用主图的文件名主干加自己的扩展名。这是上面那条性质的唯一例外：它的路径取决于搭档。单独导入的文件一律按自己的内容定名；事后才发现是一对的，文件不动，按 5.3 的合并规则处理。
6. **路径一经确定永不改变**。用户事后修正拍摄时间只影响日志和数据库，不移动文件。

排序用的时间戳与命名无关，见 7.2。

### 5.3 sidecar

每个资产一个 JSON 文件。下面的例子为了省篇幅把一些键写在了同一行；实际文件每个键一行。

**字节稳定的规则**（同样的内容必须产生同样的字节，备份和"导入三次不变"都靠它）：

- UTF-8，两个空格缩进，文件末尾一个换行。
- 键按下例的顺序输出。本版本不认识的顶层键原样保留，排在已知键之后。
- 没有的值**省略**，不写 `null`。读的时候 `null` 与省略等价。
- 经纬度存到小数点后 7 位，海拔存到 0.1 米，由抽取器在写入前取整；数字按最短可还原形式输出。
- `exif.content_identifier`（抽取器 3 起）是 Apple 写在 Live Photo 的图片和视频里的同一个内容标识符，按文件里写的原样记，文件里没有就不写这个键。它排在 `exif` 的最后，所以以前的 sidecar 字节不变（第 23 节）。
- `width` / `height` 是存储的像素尺寸（没有按方向转）。抽取器 2 起，JPEG、PNG、GIF、WebP 从文件头读（不解码像素），与 EXIF 不同时以文件头为准；HEIC、AVIF、DNG（整个传感器）和视频仍取元数据里记的，没有就不写（第 21 节）。

```json
{
  "v": 1,
  "asset_id": "01JDXK3M8Q4T7W2N5R9B6C0FHZ",
  "imported_at": "2026-11-25T08:12:44Z",
  "extractor": 1,
  "blobs": [
    { "role": "primary", "content_hash": "ab12cd34…", "size": 2481923,
      "mime": "image/heic", "locator": "p:2019/06/20190612-083100-ab12cd34.heic",
      "original_name": "IMG_1234.HEIC" },
    { "role": "live_video", "content_hash": "55e0aa91…", "size": 3120044,
      "mime": "video/quicktime", "locator": "p:2019/06/20190612-083100-ab12cd34.mov",
      "original_name": "IMG_1234.MOV" }
  ],
  "exif": {
    "captured_local": "2019-06-12T08:31:00",
    "captured_offset_min": 480,
    "width": 4032, "height": 3024, "orientation": 6,
    "gps": { "lat": 22.2783, "lon": 114.1747, "alt": 12.0 },
    "camera_make": "Apple", "camera_model": "iPhone 8"
  },
  "sources": [
    { "kind": "dir", "at": "2026-11-25T08:12:44Z" }
  ]
}
```

**sidecar 与日志各管什么**（一个字段只有一个归属）

| 归 sidecar | 归日志 |
|---|---|
| 资产是否存在、`asset_id` | 标签的增删 |
| blob 列表、哈希、大小、定位符、原始文件名 | 收藏、评分 |
| 从文件里抽取出来的事实（`exif` 段） | 相册及其成员 |
| 导入来源记录 | 用户对标题、描述、拍摄时间、位置的修改 |
| | 回收站、清除、隐藏 |
| | 人物命名、must/cannot-link（P4） |

规则：

- **sidecar 只有导入器写**。用户操作永远不改 sidecar。导入器在两种情况下重写它：给资产补 blob（Live Photo 后到的视频），或抽取器版本升级后重新抽取（`extractor` 字段加一）。
- **事后合并两个资产**（先单独导入了视频，后来才认出它是某张 Live Photo 的另一半）：这是导入器的动作，不是用户操作。导入器把被并入方的 blob 加进保留方的 sidecar，再把被并入方的 sidecar 改写成一个存根：

  ```json
  { "v": 1, "asset_id": "<被并入方>", "merged_into": "<保留方>" }
  ```

  存根留在原来的键上，文件不移动。重建时存根生成一条别名，日志里对被并入方的引用一律解析到保留方。`merged_into` 字段 P0 就保留并在重建里处理；合并动作本身 2026-11-27 实现，只合并"一张图片加它的一段视频"，不写日志，见第 23 节。
- **从别的系统迁来的"人给的数据"进日志，不进 sidecar。** Immich 的相册、收藏、人名在迁入时写成日志操作，`actor` 记为 `migrate:immich`，来源等级是 User（计划 3.13）。
- **ML 的产出两处都不进**，放在 `derived/`，可整批重算（计划 3.9）。
- 字段的生效值按来源取：日志里的用户修改 > sidecar 的 `exif` > `derived/` 里的 ML 结果（计划 3.4）。

### 5.4 操作日志

每库一份，分段存放的 JSON Lines。

```
meta/<slug>/journal/
  seg-000000000001.jsonl      已封口
  seg-000000004097.jsonl      当前段
```

**段**

- 文件名里的数字是该段第一条记录的序号。
- 每段第一行是段头，记下上一段的摘要：

  ```json
  {"type":"segment","v":1,"first_seq":4097,
   "prev":{"name":"seg-000000000001.jsonl","records":4096,"last_seq":4096,"blake3":"…"}}
  ```

- 段写到 4096 条或 8 MiB 就封口，开新段。封口的段不再改动，`verify` 用后一段段头里的哈希核对它。

**记录**

```json
{"v":1,"seq":4098,"ts":"2026-11-25T08:20:01Z","actor":"user:01JD…",
 "op_id":"01JDXM…","op":"tag.add","args":{"assets":["01JDXK3M…"],"tag":"海边"}}
```

| 字段 | 含义 |
|---|---|
| `seq` | 库内单调递增，从 1 起，由服务端分配，不跳号 |
| `actor` | `user:<id>`、`system:gc`、`migrate:immich` 等 |
| `op_id` | 客户端生成的幂等编号（ULID）。同一 `op_id` 只会被追加一次 |
| `op` / `args` | 见下表 |

**P0 实现的操作**（够用来验证"重建"）

| op | args | 语义 |
|---|---|---|
| `tag.add` / `tag.remove` | `assets[]`, `tag` | 集合增删。同一（资产，标签）以序号大的为准 |
| `favorite.set` | `assets[]`, `value` | 后者生效 |
| `album.create` | `album_id`, `title` | |
| `album.rename` / `album.delete` | `album_id`, … | |
| `album.add` / `album.remove` | `album_id`, `assets[]` | 集合增删 |
| `field.set` / `field.clear` | `asset`, `name`, `value` | 用户覆盖某个字段；`clear` 回落到 EXIF 值。字段见下表 |
| `asset.trash` / `asset.restore` | `assets[]` | 进出回收站 |
| `asset.purge` | `asset`, `content_hashes[]` | 永久删除，见 6.5 |

`field.set` 能改的字段和值的形状：

| `name` | `value` |
|---|---|
| `title`、`description` | 字符串 |
| `captured` | `{"local": "YYYY-MM-DDTHH:MM:SS", "offset_min": 整数}`，`offset_min` 可省 |
| `gps` | `{"lat": 数字, "lon": 数字}` |

其余细节：

- 标签的比较键是去掉首尾空白后转小写。显示名取第一次出现的写法，之后不变。
- `album.create` 遇到已存在的 `album_id` 不生效（先建的为准）。`album_id` 限 `[A-Za-z0-9_-]{1,64}`。
- `asset.trash` 记下的进回收站时间取记录的 `ts`；已在回收站的再次 `trash` 不改时间。
- 在线提交时先校验：引用了不存在的资产或相册、值的形状不对，直接拒绝，不写日志。重放时宽松：见下。

之后新增操作只加不改。读到不认识的 `op` 时：`rebuild` 跳过并计数，`verify` 报警告，不当成错误，这样旧版本程序能读新版本写的日志。

**当前段的残尾**：启动时若当前段的最后一行没有换行符或解析不了，就把文件截到最后一条完整记录。这样做是安全的：确认只在 fsync 之后发出（6.5），残缺的那条从未被确认过。只有当前段的最后一行享受这个待遇，其余位置的坏行一律是损坏，由 `verify` 报错。

**`op_id` 保留多久**：只对最近 10 万条记录去重（按 `seq` 算，不按时间算）。重建时从日志尾部重新填充这张表，所以它也是日志的确定性函数。

**引用了不存在的资产**（已被清除，或 sidecar 丢了）：重放时跳过这一条里的那个资产，计数上报，不中断。

**检查点（没有实现，量过之后决定不做）**

v0.1 设想每封口一段就把折叠后的状态写成检查点，重建时从最新的检查点接着重放。没有做：重建一律从第一条记录重放。2026-11-27 量过（数字在 8.2）：10 万个资产加 10 万条记录的重建 17.3 秒，加 100 万条记录 28.1 秒，一条记录的重放约 12 微秒，都在 8.2 的一分钟之内，用户据此定下不做。检查点要求"从状态入库"的第二条代码路径，会削弱"在线与重建走同一条路径"这个性质，没有数字逼着就不值得。重建超过一分钟时再考虑；届时它只能是缓存（放在 `db/` 或 `derived/`，按段链的哈希校验，删掉只是变慢），不是真相，段文件照旧一律保留。

---

## 6. 写入顺序与崩溃恢复

### 6.1 原则

**提交点是 sidecar 的改名。** sidecar 出现在最终位置之前，这次导入对系统来说没发生过；出现之后，这个资产就存在了，即使数据库还不知道。

### 6.2 导入一个文件的步骤

| 步 | 动作 | 落盘保证 |
|---|---|---|
| 1 | `stage`：流式写入 `.staging/`，同时算 `content_hash` | — |
| 2 | 查索引：库内是否已有这个 `content_hash` | — |
| 2a | 已有，且 `stat` 确认那个 blob 还在、大小相符 → `discard`，走 6.3 的重复导入流程，结束 | — |
| 2b | 已有，但 blob 不见了或大小不对 → 用这份暂存把它补回原定位符（`restore`），计入导入报告的"已修复"，结束。sidecar 不动 | 同 4–5 |
| 3 | 从暂存文件嗅探类型、抽取元数据，得到 `NameHint` | — |
| 4 | 攒够一批（默认 64 个文件或 256 MiB）后 `sync_staged` | **这一批的文件内容落盘** |
| 5 | 逐个 `commit` 改名到最终路径，然后 `sync_dirs` | **目录项落盘** |
| 6 | 逐个 `put_sidecar` | **每个 sidecar：临时文件 fsync → 改名 → 目录 fsync** |
| 7 | 一个数据库事务写入这一批的资产、blob、字段 | 数据库自己的持久性 |

第 2 步查的是数据库，而同一批里前面的文件要到第 7 步才进数据库。所以提交线程另外维护一个"本批已见哈希"的集合，同一批里出现两个相同文件时，第二个按重复处理。

顺序里有两条保证：

- **内容先落盘，后改名**（第 4 步在第 5 步之前）。所以最终路径上的文件要么不存在，要么是完整的，不会有写了一半的原图顶着正式的名字。
- **原图先落盘，后写 sidecar**（第 5 步在第 6 步之前）。所以有 sidecar 就有原图。

第 6 步之前还有一道防线：**若要写的键上已经有一个能解析的 sidecar，就不覆盖它，直接把它写进数据库。** 这种情况出现在数据库比磁盘旧的时候（比如只恢复了旧的 `db/`）：索引里查不到这个哈希，但资产其实存在。覆盖会换掉 `asset_id`，日志里对它的所有引用就都断了。

按批做是因为 macOS 上真正落盘要用 `F_FULLFSYNC`，逐文件做太慢（计划 3.10）。P0 的实现里，原图内容和 sidecar 仍是每个文件各刷一次，只有目录项是按批刷的；实测每个文件的刷盘开销约 10 毫秒，见第 15 节。

**Windows 上第二条保证打折扣**：那里不能 fsync 目录，断电后可能出现"sidecar 在、原图的目录项丢了"。这种情况 `verify` 会报缺失；重新导入同一个文件时由步骤 2b 补回。这是一条写明的局限，没有测过，也测不了：崩溃注入测试只模拟进程被杀，进程被杀不会丢目录项，所以那些测试在 Windows 上并没有、也不需要放宽（此前这里写的"崩溃注入测试在 Windows 上允许这一种结果"不对，2026-11-28 更正）。见 25.4。

### 6.3 重复导入

`content_hash` 在库内已存在时：

- 不写任何 blob，不生成新资产。
- 若这次导入带来了 sidecar 里空缺的事实（例如另一个来源给出了原始文件名），导入器重写 sidecar 补上，并在 `sources` 里加一条。已有的值不覆盖。
- 若这次导入带来了"人给的数据"（Immich 的相册），照常写日志操作，由日志的幂等保证不重复。

验收：同一批照片导入三次，资产数不变，sidecar 字节不变（第二、三次没有新事实可补）。

### 6.4 每个崩溃点留下什么，怎么处理

| 崩溃在 | 磁盘状态 | 处理 |
|---|---|---|
| 步骤 1–4 | `.staging/` 里有残留，最终路径上什么都没有 | 启动时清空 `.staging/` |
| 步骤 5 之后，6 之前 | 完整的原图在最终路径，没有 sidecar（**孤儿原图**） | 重跑同一次导入即可自愈：`commit` 发现目标已存在且内容相同，返回 `AlreadyPresent`，流程继续写 sidecar。不重跑的话，`verify` 会报出孤儿，`repair --adopt-orphans` 可以收编 |
| 步骤 6 之后，7 之前 | 有 sidecar，数据库里没有 | 启动时自动对账，见下 |
| 步骤 7 中途 | 数据库事务回滚 | 同上 |

**自动对账**：导入开始时在 `meta/<slug>/` 下创建 `.importing` 标记文件，正常结束时删除。写入方启动时若标记还在，就把该库的全部 sidecar 重新写入一遍数据库（写入是幂等的覆盖，所以被重写过的 sidecar 也会更新到），然后删标记。这一步不重放日志。

**写入方每次启动做的事**，按顺序：清空暂存区；截掉日志残尾并清掉临时文件；有 `.merging` 标记就先把没做完的合并做完（第 23 节，之后必定整库重建）；数据库缺失、损坏、版本不符、库集合与磁盘不一致、或已应用的序号超过日志末尾时整库重建；否则对账（如有标记），再重放数据库还没应用的日志记录。`fotela repair` 只做这些事并报告做了什么。

**孤儿原图不自动收编**，只由显式的 `repair --adopt-orphans` 处理，并且会跳过内容哈希在"已清除集合"里的文件（见 6.5）。原因是自动收编可能把用户刚删掉、还没删干净的照片复活。收编有两个限制：它不知道原始文件名；它不做配对，一对 Live Photo 会被收编成两个资产。所以能重跑导入就重跑导入。

### 6.5 日志追加与清除

**追加一条用户操作**

1. 分配 `seq`，把记录追加到当前段并 fsync。（P0 一条记录一次 fsync。2026-11-27 起有了合并刷盘，但不是按 5 毫秒的窗口：一组操作一次追加，见第 22 节。应用也改成在同一个数据库事务里先做、追加成功后才提交，所以下面第 2、3 步的先后在实现里是"追加 → 提交 → 确认"。）
2. 向调用方确认成功。
3. 一个数据库事务应用这些操作，并更新该库的 `applied_seq`。

崩溃在 1 和 3 之间：启动时重放 `seq > applied_seq` 的记录。所以所有操作的应用都必须是幂等的。

**清除一个资产**（回收站到期，或用户立即清空）

1. 追加 `asset.purge`，其中带上该资产所有 blob 的 `content_hash`。
2. 删 `derived/` 下的派生物（这一步到 2026-11-30 才真的做，第 33 节；在那之前清除留下缩略图）。
3. 删 blob。删不掉的那一个留下、记下来，不算失败（33.3）。
4. 删 sidecar，有 blob 没删掉也照删。
5. 数据库里删行，把哈希记进"已清除集合"。

崩溃在任何一步之后：这条 `asset.purge` 还没被数据库应用，所以下次启动重放到它时，数据库里那个资产的行还在。重放把这一行只当作"去哪找"的线索：读出那个键上的 sidecar，**确认它的 `asset_id` 就是被清除的那个**，再按 sidecar 里列的定位符把剩下的文件删掉，然后应用这条记录。sidecar 不在、或者属于别的资产，就什么都不删。这一步检查防的是数据库比磁盘旧的情形：同一个文件清除后又被重新导入，新资产会落在同一个路径和同一个键上。整库重建时同理（sidecar 还在，所以行会被建出来）。先删 blob 后删 sidecar，是为了不产生孤儿原图。

清除之后再次导入同一个文件是允许的，会得到一个新的资产；"已清除集合"只用来拦住孤儿收编，它是日志的函数，不会因为重新导入而减少。

---

## 7. 索引（SQLite）

### 7.1 一个数据库文件

计划 v1.2 把数据库按库分文件，动机是"上锁的库"。v1.3 取消了那个功能，分文件就只剩代价：

- 跨库时间线要用 `ATTACH` 加 `UNION`，查询和分页都变复杂。
- SQLite 默认最多挂 10 个附加数据库，一家几口各有私有库再加共享库就接近上限（上限值**待复核**）。

所以改为单个 `db/index.db`，所有表带 `library_id`。删库是删行；数据库本来就是缓存，不需要"删文件即删库"的性质。加密模式下整库用系统密钥派生的密钥加密〔A4〕。

### 7.2 Schema（P0）

下面是 `crates/fotela-index/src/schema.sql` 的原文。连接打开时另设 `journal_mode = WAL`、`foreign_keys = ON`，`user_version` 记 schema 版本。

```sql
CREATE TABLE library (
  library_id   TEXT PRIMARY KEY,
  slug         TEXT NOT NULL UNIQUE,
  name         TEXT NOT NULL,
  applied_seq  INTEGER NOT NULL DEFAULT 0      -- journal applied up to here
) STRICT;

CREATE TABLE asset (
  asset_id        TEXT PRIMARY KEY,
  library_id      TEXT NOT NULL REFERENCES library,
  sidecar_key     TEXT NOT NULL,               -- fixed at creation
  imported_at     TEXT NOT NULL,
  -- effective values, resolved by source priority (user > exif)
  captured_local  TEXT,                        -- wall clock, for display
  captured_offset INTEGER,                     -- minutes from UTC, nullable
  sort_ts         INTEGER NOT NULL,            -- for ordering, UTC milliseconds
  width INTEGER, height INTEGER, orientation INTEGER,
  duration_ms INTEGER,
  lat REAL, lon REAL,
  camera_make TEXT, camera_model TEXT,
  content_identifier TEXT,                     -- Apple's, shared by the halves of a Live Photo
  title TEXT, description TEXT,
  favorite    INTEGER NOT NULL DEFAULT 0,
  trashed_at  TEXT,
  UNIQUE (library_id, sidecar_key)
) STRICT;
CREATE INDEX asset_timeline ON asset (library_id, trashed_at, sort_ts DESC, asset_id);
CREATE INDEX asset_content_identifier ON asset (library_id, upper(content_identifier))
  WHERE content_identifier IS NOT NULL;

CREATE TABLE blob (
  library_id   TEXT NOT NULL,
  content_hash TEXT NOT NULL,
  asset_id     TEXT NOT NULL REFERENCES asset ON DELETE CASCADE,
  role         TEXT NOT NULL,
  locator      TEXT NOT NULL,
  size         INTEGER NOT NULL,
  mime         TEXT NOT NULL,
  original_name TEXT,
  PRIMARY KEY (library_id, content_hash)       -- deduplication within a library
) STRICT;
CREATE INDEX blob_asset ON blob (asset_id);

-- every layer of every overridable field
CREATE TABLE asset_field (
  asset_id TEXT NOT NULL REFERENCES asset ON DELETE CASCADE,
  name     TEXT NOT NULL,
  source   INTEGER NOT NULL,                   -- 0 ML, 1 EXIF, 2 user
  value    TEXT NOT NULL,                      -- JSON
  model    TEXT,                               -- ML only
  PRIMARY KEY (asset_id, name, source)
) STRICT;

-- a merged asset's old id, kept so journal references still resolve
CREATE TABLE asset_alias (
  alias_id    TEXT PRIMARY KEY,
  library_id  TEXT NOT NULL,
  asset_id    TEXT NOT NULL,
  sidecar_key TEXT NOT NULL
) STRICT;

CREATE TABLE tag (
  tag_id     INTEGER PRIMARY KEY,
  library_id TEXT NOT NULL,
  name       TEXT NOT NULL,
  fold       TEXT NOT NULL,                    -- case-folded comparison key
  UNIQUE (library_id, fold)
) STRICT;
CREATE TABLE asset_tag (
  asset_id TEXT NOT NULL REFERENCES asset ON DELETE CASCADE,
  tag_id   INTEGER NOT NULL REFERENCES tag,
  source   INTEGER NOT NULL,
  PRIMARY KEY (asset_id, tag_id)
) STRICT;

CREATE TABLE album (
  album_id   TEXT PRIMARY KEY,
  library_id TEXT NOT NULL,
  title      TEXT NOT NULL
) STRICT;
CREATE TABLE album_asset (
  album_id TEXT NOT NULL REFERENCES album ON DELETE CASCADE,
  asset_id TEXT NOT NULL REFERENCES asset ON DELETE CASCADE,
  PRIMARY KEY (album_id, asset_id)
) STRICT;

CREATE TABLE purged (                          -- content hashes purged for good
  library_id TEXT NOT NULL, content_hash TEXT NOT NULL,
  PRIMARY KEY (library_id, content_hash)
) STRICT;

CREATE TABLE applied_op (                      -- idempotency keys, recent window
  library_id TEXT NOT NULL, op_id TEXT NOT NULL, seq INTEGER NOT NULL,
  PRIMARY KEY (library_id, op_id)
) STRICT;
CREATE INDEX applied_op_seq ON applied_op (library_id, seq);
```

被用户覆盖的字段（`title`、`description`、`captured`、`gps`）各层的值都在 `asset_field` 里，`asset` 表里是按"用户 > EXIF"解析出来的生效值。其余列直接来自 sidecar。

**`sort_ts` 怎么算**：有时区偏移就换算成 UTC；没有偏移就把本地时间当 UTC 用；读不出拍摄时间就用 `imported_at`。它只管排序，显示始终用 `captured_local`。

全文搜索表（FTS5）在 P1 加，数据来自上面这些表，不是新的真相。

### 7.3 Schema 变更

数据库是缓存，所以**不写迁移脚本**。`user_version` 与程序期望的不一致时，直接重建。这要求重建足够快，见 8.2 的性能目标。

---

## 8. 命令（P0）

| 命令 | 作用 |
|---|---|
| `fotela init <data-dir>` | 建数据目录，写 `instance.json`。P5 起加 `--encrypted` |
| `fotela library create <slug> [--name …]`、`fotela library list` | 建库、列出库 |
| `fotela import <path> --library <slug>` | 递归导入目录或单个文件。只复制，不动源目录；不跟随符号链接；跳过隐藏文件 |
| `fotela verify [--full] [--library <slug>]` | 校验，见 8.1 |
| `fotela rebuild` | 从 `meta/` 重建数据库，见 8.2 |
| `fotela repair [--adopt-orphans]` | 做一遍启动恢复并报告（6.4）；加参数时另外收编孤儿原图 |
| `fotela status` | 各库的资产数、回收站数、文件数、占用、相册数、日志序号 |
| `fotela trash add\|list\|empty`、`fotela restore` | 回收站，见第 33 节 |
| `fotela debug dump` | 输出数据库的规范转储（8.2） |
| `fotela debug op --library <slug> <op> <args-json> [--op-id …]` | 向日志提交一条操作。P1 的 API 出来之前，这是操作的唯一入口 |

数据目录用 `--data <dir>` 或环境变量 `FOTELA_DATA` 指定。

退出码：0 成功；1 发现数据问题（`verify` 有错误、导入时有文件读不了、重建时有 sidecar 用不了）；2 用法或环境错误。所有命令支持 `--json` 输出，供脚本和 P1 的管理界面使用。

### 8.1 verify 查什么

| 检查 | 默认 | `--full` |
|---|---|---|
| 每个 sidecar 列出的 blob 都存在，大小相符 | ✓ | ✓ |
| blob 的内容哈希与 sidecar 一致 | 抽样 1% | 全部 |
| 每个原图都有 sidecar（找孤儿） | ✓ | ✓ |
| sidecar 能解析，`asset_id` 不重复 | ✓ | ✓ |
| 已封口的日志段与下一段段头里的哈希相符 | ✓ | ✓ |
| 日志序号连续，不跳号 | ✓ | ✓ |
| 数据库的资产数、blob 数、`applied_seq` 与 `meta/` 一致 | ✓ | ✓ |
| 数据库的规范转储与"现在重建一次"的结果相同（8.2） | — | ✓ |

输出逐项列出问题和受影响的定位符。`verify` 只读，从不修改任何东西。

**错误与警告**。只有错误让退出码变成 1。下列状态是"写入方下次启动会自动修好"的，报成警告：

| 警告 | 含义 |
|---|---|
| `index-behind` | 日志里有数据库还没应用的记录 |
| `interrupted-import` | 有导入没跑完，数据库可能少几个资产 |
| `interrupted-merge` | 有合并没做完（`.merging` 还在）；只写了保留方、还没写存根时，同一个视频被两个 sidecar 列着，另报一条 `duplicate-content` 错误 |
| `unfinished-purge` | 日志里已清除的资产还有文件没删完 |
| `torn-journal-tail` | 当前段末尾有一条没写完的记录 |
| `no-index` | 数据库不存在或版本不符 |
| `unknown-op` | 日志里有本版本不认识的操作 |

存在前三种、`interrupted-merge` 或 `no-index` 时，`--full` 不做"与重建结果比对"那一项，因为结果必然不同。

抽样的做法：每个原图按哈希固定落在一百天里的某一天，所以每天跑一次默认的 `verify`，一百天覆盖全库一遍。

### 8.2 rebuild 的算法

1. 在 `db/` 下新建 `index.db.rebuild`，建表。
2. 对每个库：按键排序枚举 sidecar，逐个写入资产、blob、EXIF 层字段。遇到存根（`merged_into`）就记一条别名。
3. 从第一条记录起按序重放日志（没有检查点，见 5.4）。重放到 `asset.purge` 而该资产的文件还在时，先把文件删完（6.5）。
4. 对每个资产按来源优先级解析出生效值。
5. 记下每个库的 `applied_seq`，提交。
6. 把 `index.db.rebuild` 原子改名为 `index.db`。

**重建是真相文件的确定性函数**：同样的 `meta/` 重建两次，得到逻辑上相同的数据库。"逻辑上相同"用**规范转储**来定义（`fotela debug dump`）：

- 每张由 sidecar 和日志决定的表按自然键排序输出。`external_seen`（扫描读过哪些文件，第 24 节）、`watch_seen`（26 节）和 `feed_head`、`feed_change`、`feed_open`（什么时候变过什么，第 31 节）不是从真相文件来的，或者与写入的先后有关，不在转储里。
- 内部自增编号不出现：`tag_id` 换成标签的比较键。
- 没有任何资产引用的标签不输出。在线数据库里清除资产后可能留下空标签，重建则不会产生它们。
- 其余各表（含 `purged`、`applied_op`、`library.applied_seq`）全部输出。

P0 的核心测试是两条：

- 任意操作序列之后，"一直在线更新的数据库"与"此刻重建出来的数据库"规范转储相同。
- 重建两次，规范转储相同。

**同一条入库路径**：sidecar 变成行只有一个函数（`fotela_index::put_sidecar`），日志记录改动行也只有一个函数（`fotela_index::apply_record`）。在线导入、在线提交操作、启动时补应用、整库重建都调用它们，所以上面两条测试才立得住。

性能目标：10 万资产重建在 1 分钟以内（纯 JSON 解析加批量插入，不读原图）。实测 10 万资产加 10 万条日志记录 17.5 秒（M 系列 Mac，release 构建，`cargo run --release -p fotela-core --example bench -- rebuild 100000 100000`）。

2026-11-27 为了决定要不要检查点又量了一次（M 系列 Mac，release 构建，`bench -- rebuild <资产数> <记录数>`，两次都以"重建出的索引与在线的相同"结束）：

| 资产 | 日志记录 | 重建 |
|---|---|---|
| 100,000 | 100,001 | 17.28 秒 |
| 100,000 | 1,000,001 | 28.09 秒 |

（2026-11-30 加了第 31 节的盖戳之后：19.61 秒和 38.90 秒，见 31.3。）

一条记录的重放约 12 微秒，10 万个 sidecar 的入库约 16 秒；到 100 万条记录时日志还不到重建的一半，检查点最多省掉这一部分。**门槛就是上面的一分钟（用户 2026-11-27 定）：两个数字都在门槛之内，检查点不做**，重建超过一分钟时再考虑（5.4）。启动时的补应用没有单独量：`Instance::open` 从 `applied_seq + 1` 重放，而提交一组操作时，索引在一个事务里更新，日志追加成功之后才提交这个事务，所以启动时没应用的只是一次崩溃留下的那一组；索引缺失或版本不符走的是整库重建，就是上表的数字。

---

## 9. 依赖

P0 的依赖已用 `cargo-deny` 核对（2026-11-25），许可白名单写在仓库根的 `deny.toml`，CI 里每次提交都查。之后各阶段的依赖仍是凭既有了解填写，用到时再核。

**P0（实际使用）**

| 用途 | crate | 许可 |
|---|---|---|
| 哈希 | `blake3` | CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception |
| SQLite | `rusqlite`（`bundled`，随包编译 SQLite） | MIT |
| 序列化 | `serde`、`serde_json` | MIT OR Apache-2.0 |
| ID | `ulid` | MIT |
| 命令行 | `clap` | MIT OR Apache-2.0 |
| EXIF 与视频容器元数据 | `nom-exif` | MIT |
| 类型嗅探 | `infer`，加本项目自己的 ISO BMFF 品牌判断 | MIT |
| 时间 | `chrono`（只因为 `nom-exif` 的类型用它） | MIT OR Apache-2.0 |
| 目录遍历 | `walkdir` | Unlicense OR MIT |
| 错误 | `thiserror` | MIT OR Apache-2.0 |

连同间接依赖，全部落在白名单内：MIT、Apache-2.0（含 LLVM 例外）、CC0-1.0、Unlicense、Zlib、Unicode-3.0。没有 copyleft。

与 v0.1 候选的出入：

- **EXIF 和视频用同一个库 `nom-exif`**，没有用 `kamadak-exif`。它能直接读 HEIC 容器里的 EXIF，已用真实编码的 HEIC 验证。
- **它读不出 MOV 里带时区的 `creationdate`**（ffmpeg 写出的文件上验证过，只拿到 UTC 的容器时间）。这个字段决定路径，所以由 `fotela-media` 里一个约一百行的解析器自己读，并用 `ffprobe` 的输出做交叉测试。
- **`chrono` 被 RustSec 标为无人维护**（RUSTSEC-2026-0543，不是漏洞）。它经 `nom-exif` 进来，换不掉；`deny.toml` 里记了一条带理由的豁免。若 `nom-exif` 迟迟不换，P1 要评估替换方案。
- 没有用 `rustix` / `windows-sys`：不覆盖改名、目录刷盘、文件锁用标准库就够。没有用 `tracing`：P0 是命令行，直接输出。
- 平台调用和日志这两项到 P1 再定。

**之后的阶段**

| 阶段 | 用途 | 候选 | 许可 | 状态 |
|---|---|---|---|---|
| P1 | HTTP | `axum`、`tokio` | MIT | **已用**，见第 16 节 |
| P1 | 图像解码与缩放 | `image`（`fast_image_resize` 没有用） | MIT OR Apache-2.0 | **已用**，见第 16 节 |
| P1 | HEIC 解码 | libheif + libde265（动态库） | LGPL-3 | **已核实**〔A8〕；试做结果和另一种做法见第 17 节 |
| P1 | RAW | `rawler`（在 `fotela-raw` 里） | LGPL-2.1 | **已核实**〔A8〕；**已用**（2026-11-25），只在 `fotela-raw` 里，`deny.toml` 的禁用规则保证别的 crate 不能依赖它，见第 18 节 |
| P4 | 推理 | ONNX Runtime 的 Rust 绑定 | MIT | 待复核，另需确认遥测开关（痛点 #7） |
| P5 | AEAD | `chacha20poly1305` | MIT OR Apache-2.0 | 待复核 |
| P5 | 口令派生 | `argon2` | MIT OR Apache-2.0 | 待复核 |
| P5 | 内存清零 | `zeroize` | MIT OR Apache-2.0 | 待复核 |
| P5 | 数据库加密 | `rusqlite` 的 `bundled-sqlcipher-vendored-openssl` | — | **已核实**需要 OpenSSL〔A4〕 |

本文不引用任何第三方库的函数签名；用到时以各库当时的文档为准。

工具链：Rust stable（开发时为 1.100），2024 edition，最低 1.89（用到标准库的文件锁）。CI 配置在 `.github/workflows/ci.yml`：三平台矩阵跑格式检查、clippy、全部测试，另有一个作业跑 `cargo deny check`。2026-11-25 起它在 GitHub 上随每次推送运行：macOS、Linux（x86_64）、Windows 和 `cargo deny` 都通过，测试用 `--no-fail-fast`，一个测试程序失败了其余的照样跑完。

---

## 10. 之后各阶段的轮廓

只写到"P0 需要为它留什么"的程度，各阶段开工前再各自细化。

| 阶段 | 要点 | P0 为它留的东西 |
|---|---|---|
| P1 服务端 | axum；时间线按 `(sort_ts, asset_id)` 游标分页；缩略图地址形如 `/t/<asset_id>/<size>?v=<hash8>`，内容不变地址就不变 | `asset_timeline` 索引；`derived/` 的位置 |
| P1 账号 | `meta/system/` 整文件快照；口令和分享 token 只存哈希 | `MetaStore::put_doc` |
| P1 外部库 | `ExternalStore` 实现 `BlobStore` 的只读部分 | 定位符的 `x:` 形式；`Capabilities` |
| P1 监视目录 | 复用导入管线，入口不同 | 导入管线对来源无感 |
| P1b 迁入 | 各来源适配器产出"文件 + 事实 + 人给的数据"三样 | 5.3 的归属规则 |
| P2a 整理 | 相册的读路径（列表、打开、增删、改名、删除、封面）；今天 `album` 和 `album_asset` 两张表只有写的一方，没有任何读的路由 | `album`、`album_asset` 两张表；日志里的相册操作 |
| P2b 一家人用一个库 | 库可以有不止一个可写的人；相册属于库，成员都能改（计划 D22，2026-11-30） | 库级授权已经有了；相册的归属要在这里定死 |
| P3 分享 | 独立监听端口 | 无 |
| P4 ML | 产出只进 `derived/` 和 `asset_field` 的 Ml 层；**人脸属于库，不属于账号**（D22） | `asset_field.source` |
| P5 加密 | 附录 A | 存储层接口；格式规范 |
| P6 备份〔A6〕 | 用 restic（第 34 节，2026-12-01 起；远端的加密和对象名也交给它）；**恢复演练是"能给别人用"的第一道闸**（计划 D21） | `instance_id`；sidecar 字节稳定 |
| P7 打包与发布 | 一个（系统，CPU）一个文件夹形状的压缩包；Docker 镜像 | 无 |

---

## 11. P0 之后不能改的东西

改动以下任何一项都意味着已有数据要迁移，所以 P0 定稿时要逐条确认：

1. 第 3 节的全部标识符格式。
2. 定位符对上层不透明（4.2）。
3. 明文模式的命名规则（5.2）。
4. sidecar 的 v1 字段含义和字节稳定规则，以及"只有导入器写 sidecar"（5.3）。协议 crate 里有一个逐字节比对的测试守着它。
5. 日志记录的信封字段、段头格式、P0 那批操作的语义、`field.set` 的四个字段（5.4）。同样有逐字节比对的测试。
6. sidecar 与日志的归属划分（5.3 的表）。
7. 提交点是 sidecar 改名（6.1）。
8. `SidecarKey` 创建后不变，以及存根与别名的含义（4.4、5.3）。

2026-11-28 起，账号文档 `meta/system/accounts.json` 的 v1 格式（27.1）也在此列：只增不改，有逐字节比对的测试。2026-12-01 起，备份的标签和两个快照的内容、`backup.json` 的 v1（第 34 节）也在此列。

可以随便改的：数据库 schema、`derived/` 的布局、命令行参数、一切内存里的数据结构。

格式演进的办法：sidecar、日志记录、段头各自带 `v`。新增字段不升版本，读的一方忽略不认识的字段；改变已有字段的含义才升版本。

---

## 12. 测试策略（P0）

| 类别 | 内容 |
|---|---|
| 存储接口一致性 | 一套针对 `BlobStore` / `MetaStore` 的黑盒测试。P0 跑明文实现，P5 原样跑加密实现（风险 16） |
| 重建等价 | 属性测试：随机生成导入与操作序列，断言在线数据库与重建结果的规范转储相同（8.2） |
| 崩溃注入 | 在 6.2 和 6.5 的每一步之间强制退出，重启后断言：`verify` 无错误，或只报孤儿且 `repair` 后无错误 |
| 幂等 | 同一批导入三次；同一条 `op_id` 提交三次 |
| 命名确定性 | 同一个文件经不同路径、不同修改时间导入，得到相同定位符 |
| 样本集 | 一组许可清楚的真实文件：各厂 JPEG、HEIC、Live Photo 对、无 EXIF 的 PNG、截图、各种 MOV/MP4、损坏和截断的文件 |
| 平台 | 三平台 CI；Windows 上专测长路径、保留名、结尾带点或空格的名字；Linux 上专测只差大小写的名字；macOS 上专测 NFD 文件名（实际做了什么见第 25 节） |
| 规模 | 1 万张真实照片的端到端（P0 验收）；10 万条合成 sidecar 的重建计时 |

**现状**（2026-11-25，macOS）：74 个测试全部通过，`clippy` 无告警。

| 类别 | 做到了什么 | 没做到什么 |
|---|---|---|
| 存储接口一致性 | 一套黑盒测试，明文实现通过；以函数形式导出，P5 的加密实现直接调用 | — |
| 重建等价 | 24 组随机序列，每组 90 步，含导入、全部 13 种操作、清除、大小写不同的标签、重启、删库、显式重建；另有一个 301 组 × 250 步的长跑，同样通过（默认不跑，约 14 分钟：`cargo test --release -p fotela-core --test equivalence -- --ignored`） | 自写的随机生成器，没有自动缩小反例 |
| 崩溃注入 | 导入的 6 个故障点 × 多个时机共 24 种崩溃，各走"重跑导入"和"只修复不重跑"两条路；日志追加 1 种；清除 4 种 | **只模拟进程被杀，不模拟断电**。它验证的是操作顺序留下的状态可恢复，不能验证每次刷盘真的到了盘上 |
| 幂等 | 同一批导入三次，真相文件逐字节不变；同一 `op_id` 提交三次只记一条，跨重启、跨重建也成立 | — |
| 命名确定性 | 同一文件换路径、换文件名、换修改时间，定位符相同 | — |
| 校验的检出能力 | 缺原图、截断、静默改一位、孤儿、坏 sidecar、重复的 `asset_id`、封口段被改、少记录、少整段、当前段中间有坏行、数据库被改、数据库缺行，逐一构造并断言被报出；并断言 `verify` 前后磁盘不变 | — |
| 测试本身是否有效 | 手工做了 8 处"故意改坏"（如清除时先删 sidecar、重建不裁剪幂等表、提交时覆盖已有文件），每一处都有测试失败 | 不是系统性的变异测试 |
| 样本集 | 合成的 JPEG / PNG / MOV / MP4（元数据是真的，没有可解码的像素）；4 个真实编码的文件，由 ffmpeg 和 macOS 的 sips 生成，来源记在 `crates/fotela-media/tests/fixtures/README.md`；8 种容器（gif、png、mkv、webm、avi、m4v、3gp、mov）在测试里用 ffmpeg 现场生成并核对扩展名 | **仓库里没有相机或手机拍的文件**（手工核对过二十来个，见第 15 节）；WebP、AVIF、HEIF、DNG 没有用真实编码器的输出进自动测试 |
| 平台 | macOS；2026-11-25 起 CI 三个平台；2026-11-28 加了冒烟测试、跨系统的数据目录、Windows 和 Linux 的专项测试（第 25 节） | macOS 上的 NFD 文件名没有专项测试；Windows 上只差大小写的名字没测；断电没测 |
| 规模 | 10 万合成资产的导入与重建计时 | **1 万张真实照片的端到端验收没做** |

---

## 13. 三个场景走查

用来检查上面各节拼起来有没有缺口。

### 13.1 导入一张 HEIC Live Photo

源目录里有 `IMG_1234.HEIC` 和 `IMG_1234.MOV`。

1. 遍历时把同目录、同主干名（不分大小写）的文件归成一组。P0 的配对规则：一组里恰好一张图片加一段不超过 5 秒的视频，且两者都是库里没有的新内容，才配成一对；其余情况各自成为独立资产。两半分开导入的，事后用 `fotela repair --pair-live-photos` 按 Apple 的内容标识符补配（第 23 节）。
2. 工作线程对两个文件各做 `stage`，得到两个 `content_hash`。
3. 查索引，两个哈希都不存在。
4. 从暂存的 HEIC 读出 EXIF：`DateTimeOriginal = 2019:06:12 08:31:00`，偏移 +08:00。P0 不解码图像。
5. 批次满，`sync_staged`，两个文件的内容落盘。
6. 主图 `commit`，`NameHint{captured: 2019-06-12T08:31:00, ext: "heic"}` → `p:2019/06/20190612-083100-ab12cd34.heic`。
7. 视频 `commit`，`NameHint{stem_of: 主图定位符, ext: "mov"}` → 同名 `.mov`。然后 `sync_dirs`。
8. 生成 `asset_id`，写 sidecar 到 `…ab12cd34.heic.json`（5.3 的例子就是这一张）。
9. 数据库事务：一行 `asset`，两行 `blob`，若干 `asset_field`（Exif 层）。`sort_ts` 由本地时间和偏移算出。

没有写日志：资产的存在由 sidecar 表达。

### 13.2 删掉数据库后重建

1. 启动时发现 `db/index.db` 不存在，或用户执行 `fotela rebuild`。
2. 按 8.2：枚举 sidecar → 写入资产与 EXIF 层 → 从第一条记录重放日志 → 解析生效值 → 改名替换。
3. `asset_id`、定位符都来自 sidecar，所以相册、标签对资产的引用全部对得上。
4. 账号与分享（P1 起）从 `meta/system/` 的快照恢复，不靠日志。
5. 登录会话不落盘，重建后需要重新登录。缩略图在 `derived/`，没被删就继续用。

### 13.3 导入中途崩溃

设 1000 个文件的导入在第 300 个附近断电，批大小 64。

1. 前 4 批（256 个）已完整走完 6.2 的全部步骤，不受影响。
2. 第 5 批的状态取决于断电时刻：
   - `sync_staged` 之前或之中：最终路径上什么都没有，只有 `.staging/` 里的残留。
   - 改名进行到一半：已改名的是完整的孤儿原图，其余还在 `.staging/`。
   - sidecar 写到一半：一部分有 sidecar，一部分是孤儿。
   - sidecar 写完、数据库事务之前：都有 sidecar，数据库里没有。
3. 重启：清空 `.staging/`；发现 `.importing` 标记，执行自动对账，把有 sidecar 而数据库没有的补进去。
4. 用户重跑同一条 `import` 命令：
   - 前 256 个加上已对账的：哈希已存在，跳过。
   - 孤儿原图：索引里查不到，照常暂存；`commit` 读出已有文件、哈希相同，返回 `AlreadyPresent`，接着写 sidecar，转正。
   - 其余：正常导入。
5. 结束后 `verify` 应为零错误。若用户没有重跑，`verify` 会报出孤儿，不会静默。

---

## 14. 开工前要定的事（已结）

1. 第 0 节的 A1–A8：2026-11-25 确认。
2. 本文改动计划的三处：随同确认。
3. 命名：可执行文件叫 `fotela`。
4. P0 的 Live Photo 配对只按"同目录、同主干文件名"：按此实现，另加了"视频不超过 5 秒"的条件（13.1）。
5. 样本集从哪来：**仍未定**，见第 15 节。

---

## 15. P0 的现状与未完成项

代码在仓库里，六个 crate：`fotela-protocol`、`fotela-store`、`fotela-media`、`fotela-index`、`fotela-core`、`fotela`。

**离 P0 验收还差的**

1. **真实照片的验收只做了一小批**（2026-11-25）。按你的意思没有导一万张，只从 Google Takeout 里取了 918 个文件（7.5 GiB：608 张 JPEG、206 个 DNG、49 个 GIF、40 个 HEIC、13 段视频、2 个 WebP），拷到本机后导入：
   - 导入 16 秒；`verify --full` 零错误；再导一遍没有新增；删掉数据库后重建 44 毫秒，再次 `verify --full` 零错误。
   - 拍摄时间的核对：能在 Takeout 的 JSON 里找到 Google 自己记的时间的 384 张照片，除一张 Google 自动生成的拼图外，全部与之相差整数个时区；13 段视频与 `ffprobe` 逐个一致。
   - 228 个文件没有日期，进了 `undated/`：172 张扫描件、49 个 GIF、其余是没有 EXIF 的图。这是对的，但说明"没有日期的照片"在真实图库里占比不小，P1 需要一个按 Takeout JSON 或文件名补时间的办法（写成日志里的 `field.set`，不改路径）。
   - **发现并修掉两个会把文件错放进 `undated/` 的问题**：手机拍的 DNG 在元数据库的流式读取下解析失败（改为失败时整文件读入内存再解析）；老安卓手机的视频把创建时间按 Unix 纪元写（按 ffmpeg 的同一条规则纠正）。两者都补了合成样本的回归测试。
   - 这两个问题都是"路径一经确定不能改"的实例：若在修之前就正式入库，这些文件会永久留在 `undated/`。**正式使用前仍应分批导入并抽查。**
2. **更早的一次核对**用的是元数据库上游仓库里的二十来个公开样本（iPhone 的 HEIC、AVIF、Live Photo 视频，vivo 与 Canon 的 JPEG），当时发现并修了索尼 XAVC 视频被跳过的问题。
3. **Linux 和 Windows**。没有编译过。代码里只有目录刷盘一处按平台区分；Windows 上"sidecar 在而原图目录项丢失"的弱保证（6.2）没有验证。（2026-11-25 更正：CI 已经在跑，Linux x86_64 和 Windows 都通过。Windows 起初所有写命令都以 `LOCK: Access is denied` 失败，原因是锁文件只以追加方式打开，Windows 不给这样的文件加锁；改成同时以读方式打开后通过。这里说的弱保证仍然没有验证。）（2026-11-28：专项测试已加，测出并修了一个 Windows 上长数据目录的问题，见第 25 节；弱保证说的是断电，仍然只是写明的局限。）

**已知的局限，P0 不打算解决**

- **数据库比磁盘旧而又没有被发现的情形**（比如只恢复了旧的 `db/`）：导入和清除的重放都不会因此破坏真相文件（各有一个测试），但数据库可能少几个资产，要等 `verify` 报出 `index-mismatch`、再 `rebuild` 才补上。启动时不做全量比对，因为那要读一遍所有 sidecar。

4. **导入的刷盘开销**。实测 2000 个小文件 19.4 秒，约每个文件 10 毫秒，几乎全是 `F_FULLFSYNC`。按此估算 1 万张照片的刷盘开销在 100 秒上下，另加读文件和算哈希的时间。可以把一批里的多次完整刷盘合成一次，但那要用到标准库没有的系统调用，正确性也要另外论证，留到有真实数据显示它是瓶颈时再做。
5. **TIFF 和 DNG 以外的 RAW 被跳过**（5.2）。导入没有变；DNG 现在有缩略图了（第 18 节）。更正：Takeout 里名为 `.CR2` 的 558 个文件和名为 `.ARW` 的 31 个文件，其中 557 个 CR2 和全部 31 个 ARW 按内容其实是 JPEG（开头是 `FF D8 FF E0`），fotela 按内容识别，早已把它们当 JPEG 导入，并没有被跳过。真正的 CR2 只有一个。
6. ~~`width` / `height` 多数时候是空的~~ 已补（2026-11-26，第 21 节）。实际只空着 135/918（GIF、部分 JPEG、一个 WebP），抽取器 2 从文件头补上，旧库用 `fotela reextract` 重写 sidecar。
7. **检查点**没实现：2026-11-27 量过，在一分钟的门槛之内，决定不做（5.4、8.2）。日志的合并刷盘（第 22 节）和合并两个资产的动作（第 23 节）后来都做了。
8. **断电下的行为没有测过**（第 12 节）。
9. **加密附录仍未经密码学审阅**；P0 没有写任何加密代码。

---

## 16. P1 的第一个切片：只读时间线（已实现，2026-11-25）

用户确认先做一个最小的只读切片，再做 P1 的其余部分。它是第 10 节 P1 那几行的子集，没有碰第 11 节里的任何一项。

**做了什么**

| 层 | 内容 | 位置 |
|---|---|---|
| 存储层 | 新接口 `DerivedStore`：`put_derived` / `get_derived`，按"库 + 种类 + 原图内容哈希"寻址。明文实现放在 `derived/<slug>/<种类>/<哈希前两位>/<哈希>`，原子写入，不刷盘 | `fotela-store` |
| 媒体层 | `thumbnail`：解码、缩放、按 EXIF 方向转正、输出 JPEG。只支持 JPEG、PNG、GIF、WebP（纯 Rust 解码器，许可都在白名单内） | `fotela-media/src/thumb.rs` |
| 索引层 | 只读查询：时间线分页、计数、取主 blob | `fotela-index/src/query.rs` |
| 核心层 | `Viewer`：拿共享锁，只读打开索引，对外给出库列表、时间线分页、缩略图 | `fotela-core/src/view.rs` |
| 可执行文件 | `fotela serve [--port N]`：axum，一个内嵌的网页（当时是三个手写的静态文件；2026-11-30 起是第 32 节的） | `fotela/src/serve.rs`、`web/` |

**接口**

| 路径 | 说明 |
|---|---|
| `GET /api/libraries`（2026-11-30 删了，用 `/api/v1/libraries`，第 31、32 节） | 各库的 `slug`、名称、有日期与无日期的资产数 |
| `GET /api/timeline?library=&undated=0\|1&after=&limit=`（2026-11-30 删了，用 `/api/v1/libraries/<slug>/timeline`） | 一页时间线，新的在前；`next` 是下一页的游标 |
| `GET /t/<asset_id>/<256\|1440>?v=<版本>` | 缩略图。地址里的版本与内容相符时标为不可变缓存 |
| `GET /o/<asset_id>` | 原图，按存储里的字节原样给出，支持单段字节范围（2026-11-25 加，见下面"看原图和放视频"） |

**定下来的做法**

- **游标**是 `(sort_ts, asset_id)`，排序是 `sort_ts` 降序、`asset_id` 升序。同一秒的连拍和同一次导入的无日期文件有大量相同的 `sort_ts`，所以必须有第二个键。查询直接走 `asset_timeline` 索引，有测试断言不产生临时排序。
- **有日期和无日期是两条时间线**。无日期资产的 `sort_ts` 是导入时间，混在一起会全部堆在"今天"。
- **缩略图两档**：256（网格）和 1440（单张查看），与计划 3.3 一致。按需生成，生成后放进 `derived/`。小于目标尺寸的图不放大。
- **缩略图的版本** = 原图哈希前 8 位 + `THUMB_VERSION` + 索引里记的方向。它同时出现在 `derived/` 的种类名（`thumb256-v2-o6`）和地址的 `v=` 里。改了解码或缩放的做法就把 `THUMB_VERSION` 加一；将来抽取器升级后读出的方向变了，版本也跟着变。两种情况下旧文件和浏览器缓存都自动失效。现在是 2：从这一版起缩略图带上原图的色彩描述文件（17.8）。
- **方向只转一次**：解码器不处理 EXIF 方向，由 `thumbnail` 按 sidecar 里记的方向在缩放之后转正。
- **出不了缩略图的不缓存**：类型不支持或文件解不开时返回 404 加 `no-store`，`derived/` 里不留东西，网页自己画占位格。将来支持 HEIC 后不需要清任何缓存。
- **临时的缩略图也不缓存**：HEIC 由带不了色彩描述文件的解码器（退路上的 ffmpeg）解出来时，图照样返回，但不写进 `derived/`，响应是 `no-store`、不带 `ETag`（17.8）。
- **解码限流**：同时解码的请求数不超过核数（上限 8）；解码器的内存上限 1 GiB。
- **只读**（**2026-11-27 起不再成立，见第 22 节**；下面是当时的做法）：`serve` 拿的是共享锁。它运行期间 `import`、`repair`、`rebuild` 等写命令会以"目录在用"退出；多个 `serve`、`verify`、`status` 可以并存。索引缺失、落后于日志或有未完成的导入时，`serve` 拒绝启动并提示先跑 `fotela repair`，因为只读打开不做恢复。
- **只听本机**：（账号 2026-11-28 做了，见第 27 节；监听别的地址同一天也做了，见第 28 节：`--listen`、`--origin`。不给 `--listen` 时仍如下文。）没有账号，所以只绑定 `127.0.0.1`，没有改监听地址的参数；并且只应答 `Host` 是 `127.0.0.1:<端口>` 或 `localhost:<端口>` 的请求，防止别的网页把自己的域名解析到本机来读图库。响应带内容安全策略，页面里没有内联脚本和样式。

**没做的**（都留给 P1 的后续）

- ~~视频的缩略图~~：已做（第 19 节）。HEIC 见第 17 节，DNG 见第 18 节。
- ~~看原图、放视频~~：已做（下面"看原图和放视频"）。不做转码：浏览器放不了的视频给出静帧和下载链接。
- 账号（2026-11-28 做了，见第 27 节）、上传、任何写操作。
- 网格的虚拟化：现在是一次 240 条的无限滚动，DOM 只增不减。几千张没问题，十万张要等 P2。
- 缩略图预生成：现在是第一次看到时才生成。实测 659 张真实照片的 256 档并发生成共 2.6 秒，所以暂时不需要。
- 网格用正方形裁切，不依赖宽高（宽高自 2026-11-26 起都有了，见第 21 节）。

**看原图和放视频**（2026-11-25，OpenSpec 变更 `serve-originals-and-video`）

- **`/o/<asset_id>`** 给出资产主文件的原始字节，经 `Viewer::original` 从存储层读出，处理函数拿不到路径或定位符。回收站里的、不存在的、格式不对的 id 一律 404 加 `no-store`。它和别的接口一样经过 `Host` 检查和同一套安全响应头。
- **字节范围**：只认一段，三种写法 `bytes=a-b`、`bytes=a-`、`bytes=-n`，结尾超出文件时截到末尾；起点在文件末尾或之后（以及 `bytes=-0`）是 416，带 `Content-Range: bytes */<长度>`；多段、别的单位、写错的一律忽略，给整个文件（RFC 9110 允许）。解析在 `fotela/src/range.rs`，是一个纯函数，有逐行的表格测试。
- **响应头**：`Content-Type` 用导入时按内容判定的类型；`ETag` 是加引号的内容哈希（强校验）；`Cache-Control: private, no-cache`（字节虽然不会变，但资产可能被放进回收站，所以不能"永远缓存"，每次问一下，答 304）；`Accept-Ranges: bytes`；`If-Range` 与当前 `ETag` 不同时给整个文件；`Content-Disposition: inline`，带导入时的文件名（`filename*=UTF-8''…` 百分号编码，另有一个非 ASCII 字符换成 `_` 的 `filename`）。HEAD 由 axum 的 GET 路由附带。
- **流式**：每次在阻塞线程上读 256 KiB，一个请求同时只有一块在内存里；客户端断开就丢弃流、关闭文件。**不占解码的名额**：那个信号量限制的是解码，一段暂停的视频会占着名额几分钟。
- **内容安全策略**加了 `media-src 'self'`，别的不变。
- **网页**：视频打开后是 `<video controls preload="metadata" playsinline>`，来源是 `/o/<id>`，有缩略图时以 1440 那一档作静帧；不自动播放。浏览器触发 `error` 事件时换成静帧（没有就是占位格）、一句"This browser cannot play this video."和下载链接；不事先用 `canPlayType` 猜。翻到别的资产或关掉查看器时先摘掉 `error` 监听，再暂停、去掉 `src`、`load()`，这样浏览器才会结束下载。每个资产的说明栏都有一个 "Original" 链接（带 `download`，存成导入时的名字）。照片仍然显示缩略图，不显示原图：HEIC 和 DNG 的原图浏览器显示不了，每翻一张就下一张一千多万像素的 JPEG 也不是查看器该做的。
- **浏览器实测**（2026-11-25，本机 macOS 上的 Chrome，无头模式，合成图库）：H.264 的 MOV、VP9 的 WebM、HEVC 的 MP4、标了 HLG 的 MP4 都能播放和拖动，`/o/` 的回答都是 206；H.263 的 3GP 和两种 AVI（Motion JPEG、MPEG-4）放不了，页面换成静帧、那句话和下载链接；照片的 "Original" 链接按导入名保存；手机宽度（390 像素）不溢出；控制台里没有页面代码产生的错误，只有浏览器自己记下的 HLG 片子缩略图 404（按设计不出图）。另用一段 81 MiB 的合成视频看了下载量：打开后不按播放，3 秒内只取了 1 MiB（1.2%），然后 Chrome 自己取消了那个请求；播放中翻到一张照片后，那个请求被取消，之后一个字节也没有再收到，页面上不再有 `<video>`。Safari 没测（无法自动驱动）。
- **验收库**（2026-11-25）：918 个资产的 `/o/` 全部与 `originals/` 里的文件逐字节相同（共 8 098 416 322 字节，14 秒）；13 段视频各取开头、中间、最后 1 KiB 三段，39 段全部与文件相同、`Content-Range` 正确。下载其中最大的 166 MB 视频时服务进程常驻内存从 19.4 MiB 到峰值 20.0 MiB。合成测试里下载 256 MiB 的原图，内存只涨 1.4 MiB；10 个不读的下载挂着时，16 个缩略图请求 0.12 秒内全部返回。之后 `originals/`、`meta/` 与改动前的清单一致，`index.db` 和它的 WAL 逐字节不变，`verify --full` 零错误零警告。

**依赖**（第 9 节 P1 那几行的落实）

| 用途 | crate | 许可 |
|---|---|---|
| HTTP | `axum` 0.8（只开 `http1`、`json`、`query`、`tokio`）、`tokio`（`rt-multi-thread`、`net`、`sync`） | MIT |
| 解码与缩放 | `image` 0.25（只开 `jpeg`、`png`、`gif`、`webp`） | MIT OR Apache-2.0 |
| 原图的流式响应体 | `futures-util` 0.3（只开 `std`；本来就经 axum 在 `Cargo.lock` 里，2026-11-25 改为直接依赖，没有新增 crate） | MIT OR Apache-2.0 |

`axum` 的路由库 `matchit` 是 "MIT AND BSD-3-Clause"。BSD-3-Clause 原先不在白名单里，现在 `deny.toml` 里只对这一个 crate 开了例外，**这一条待用户确认**。没有用 `fast_image_resize`：`image` 自带的缩放已经够快。

**验证**

- 自动测试从 74 个增加到 97 个：游标在相同时间戳内部翻页、方向 1/3/6/8、透明底、坏文件、`derived/` 删掉后重新生成、查看前后真相文件逐字节不变、读写互斥、索引落后时拒绝启动、真实进程加真实套接字的端到端、`Host` 检查。macOS 和 Linux（arm64 容器）都通过。
- 真实数据：918 个文件的验收库上，918 个资产各列出一次；659 个可解码文件全部出图，无失败；带方向 6 和 8 的 125 张真实照片在两档尺寸下宽高都对调了（这只说明转了，转的方向是否正确靠合成图的单元测试保证）；`originals/` 与 `meta/` 的文件清单、大小、修改时间前后一致，`index.db` 逐字节不变，`verify --full` 零错误。两档缩略图共 211 MiB（1440 那一档占绝大部分）。
- 网页用无头 Chrome 在一个合成的图库上走过一遍：分月、占位格、单张查看、键盘翻页、无日期页、手机宽度，控制台无报错。
- **真实照片渲染出来的样子还没有人看过。** 验收库是私人照片，开发时只核对了数量、尺寸和响应头，没有把画面取出来看。方向、颜色是否正确，要用户自己打开网页看一眼。
- 真实数据里有一组落在"1980 年 1 月"：至少一个文件的相机时钟被重置过，它已经永久放在 1980 年的路径下。这正是"正式入库前先抽查日期"要防的事。

---

## 17. HEIC 解码（2026-11-25 试做并实现）

限时试做，回答一个问题：HEIC 的缩略图用什么解。

**结论（用户 2026-11-25 定）：解码器随 fotela 一起发布，不要求用户自己装任何东西。** 做法是在可执行文件旁边放一个 `fotela-heif/` 目录，里面是 libheif 的命令行解码器 `heif-dec` 和它的两个动态库；fotela 把它当作独立程序来调用。`PATH` 里的 `heif-dec` 或 ffmpeg 只是没带这个目录的构建（比如开发时）的后备。

用户考虑过的另一条路是"第一次打开时再下载"，没有采用：它与"默认零出站"（计划 3.12）冲突，还要有一个可信的地方托管二进制。

D9、D16 原先写的是"动态库随包发布、运行时加载"，现在是"随包发布一个独立的解码程序，运行时调用"。库还是那两个，许可上的处理也一样（见 17.7），只是不加载进本进程。用户已确认这样可以，计划里 D9、D16 和 3.10 的措辞已同步。

### 17.1 测了什么

样本是验收库里的 40 个真实 HEIC（iPhone 8 与 iPhone XS Max；18 个不需要旋转，22 个方向为 6，其中一张 16382 × 3724 的全景），加上几个合成文件（`sips` 生成，方向 3、6、8）。参照物是 macOS 自己的解码结果（`sips` 和 Quick Look）。相似度用 SSIM，缩到同样大小后比较。

| 解码器 | 结果 | 每张 1200 万像素的耗时 | 备注 |
|---|---|---|---|
| ffmpeg 9.1（本机 macOS） | 40/40 正确，方向正确 | 约 0.10 秒 | 与 macOS 的结果相比 SSIM 0.95–0.98 |
| ffmpeg 7.1.5（Debian 13 自带） | **错** | — | 不报错，返回 512 × 512 的一个瓦片。试过的映射参数都拼不出整图 |
| libheif 1.23.6 + libde265 1.0.15（Debian 13，`heif-dec`） | 40/40 正确，方向正确 | 约 0.11 秒（输出 JPEG；输出 PNG 要 1.7 秒） | 与 ffmpeg 9.1 相比 SSIM 0.999 |
| macOS ImageIO（`sips`） | 正确 | 约 0.17 秒 | 只有 macOS 有；`sips` 不转方向 |

ffmpeg 8.x 没有测过。Windows 没有测过。样本只有两款 iPhone，没有三星等其他来源的 HEIC。

### 17.2 四个发现

1. **"装了 ffmpeg"不等于能用。** 7.1 解 iPhone 照片不报错，只给出左上角一块。所以不能按版本号或"能不能启动"来判断，要让解码器先解一张已知答案的图：`fotela-media/assets/tiled-rotated.heic`（2.6 KB，12 个瓦片，带旋转，四个象限四种颜色），尺寸和四个象限的颜色都对才启用。这一项检查把 7.1 和 9.1 分开了，没测过的 8.x 也由它裁决。计划 3.10 里"ffmpeg 7 及以上"的说法已据此更正。
2. **HEIC 的方向以文件结构里的旋转属性为准，不以 EXIF 为准。** 两个解码器都会自己按这个属性转正。iPhone 同时还写了 EXIF 方向 6（`sips` 生成的 HEIC 也是两处都写），如果再按 sidecar 里的方向转一次就转过头了。所以对 HEIC：解码器的输出就是最终方向，sidecar 的方向不再使用。（JPEG 等仍然按 sidecar 的方向转，那些解码器不处理方向。）
3. **`heif-dec` 遇到截断的文件会"成功"。** 它打印一条警告，退出码为 0，写出一张尺寸完整、缺了瓦片的图。原型里把它的 stderr 收下来，出现 `Invalid input` 就当作失败。ffmpeg 9.1 对同样的文件会报错退出。
4. **颜色**：40 个真实文件全部是 Display P3。两个外部解码器给出的像素没有经过色彩转换，原型的缩略图当时没有带 ICC，在浏览器里比原图略淡；这一条后来解决了，见 17.8。

### 17.3 为什么是"调用独立程序"而不是"加载动态库"

| | 调用随包的独立程序（采用） | 把动态库加载进本进程 |
|---|---|---|
| 本程序里的 LGPL 代码 | 没有 | 没有，但要自己写 C 接口的绑定和 `unsafe` 代码 |
| 解码器崩溃或被恶意文件攻破 | 只影响那个子进程 | 在本进程里 |
| 速度 | 每张多一次进程启动和一次 JPEG 往返，实测每张约 0.12–0.14 秒 | 更快，可以直接解到缩小后的尺寸 |
| 用户要做的 | 什么都不用装 | 什么都不用装 |
| 构建 | fotela 自己的构建不需要任何额外的库；解码器由一个脚本单独构建 | 同左，另加绑定 |

真要换成进程内加载，也只换 `fotela-media/src/heif.rs` 这一层。

### 17.4 原型做了什么

- `fotela-media/src/heif.rs`：候选依次是随包的解码器（环境变量 `FOTELA_HEIF_DIR` 指的目录，然后是可执行文件旁边的 `fotela-heif/`）、`PATH` 里的 `heif-dec`、`heif-convert`（同一个程序的旧名字）、`ffmpeg`。第一次用到时逐个用已知图片检验，取第一个通过的，整个进程只检验一次。随包的那个也要过这一关。
- 解码时把原图从存储层读出来写到临时目录（存储层不对外给路径），不经过 shell 直接启动解码器，输出也写到文件；60 秒超时后杀掉；临时目录在函数返回时连同里面的东西一起删掉。
- sidecar 里有宽高时再核对一次：解出来的尺寸既不是 宽 × 高 也不是 高 × 宽 就拒绝。
- 解不出来的仍然不缓存、返回 404，网页画占位格。`serve` 启动时打印用的是哪个解码器，或者说明没找到。
- 只开了 `image/heic`。`image/heif` 和 AVIF 没有样本，没有开。

### 17.5 验证

- 自动测试 101 个。HEIC 的 4 个测试会报告实际测到了哪个解码器；环境变量 `FOTELA_TEST_HEIF` 可以写明期望，不符就失败，期望里提到的解码器没被试到也算失败。
  - macOS（本机 arm64）：`included=works,ffmpeg=works`，通过。`PATH` 里的 `heif-dec` 本机没有装，这一条在本机没有测到。
  - Linux（arm64 Debian 容器）：`included=works,heif-dec=works,ffmpeg=refused`，通过。随包的排在最前面；7.1 确实被挡在外面。
- 真实数据（本机，走 ffmpeg 9.1）：40 个 HEIC 的两档缩略图全部生成；1440 那一档与 Quick Look 的缩略图相比，SSIM 0.90–0.98，22 张需要旋转的与 Quick Look 尺寸一致、最低 0.917（用错方向的参照物比较时这个数在 0.35 以下）。真相文件与索引前后不变。
- 真实数据（Linux 容器，走随包的解码器）：40/40 解出，与 Debian 自带的 `heif-dec` 的输出逐张比较 SSIM 都是 1，平均每张 138 毫秒。
- 真实数据（本机，随包的解码器）：40/40 解出，与 ffmpeg 9.1 的输出逐张比较 SSIM 最低 0.988（差别来自它输出的是 JPEG）。
- **画面仍然没有人看过**，同第 16 节。

### 17.6 没做的

- **Windows 的解码器包没有构建过**，脚本也没有 Windows 的分支。x86_64 的 Linux 和 macOS 同样没有构建过。
- **"随包"现在只是能构建、能被找到**，还没有任何发行包。真正到用户手里要等 P7 的打包；三个平台各自构建解码器包正是风险 4 说的那件事。
- macOS 的包只有临时签名（ad-hoc），没有开发者签名和公证；从网上下载的发行包需要这两样才能直接运行，这是 P7 的事。
- Linux 的包只在 arm64、Debian 13 的 glibc 上构建和运行过；它依赖系统的 C/C++ 运行库（`libstdc++`、`libgcc_s`、`libc`），在 Alpine 这类没有它们的系统上跑不了。
- 色彩：缩略图现在带上原图的 ICC（17.8）。没做的是把像素转换到 sRGB、只用 `nclx` 代码点而没有 ICC 的 HEIC、HDR 增益图、广色域视频。
- `image/heif`、AVIF、其他厂商的 HEIC、Windows。
- 加密模式下临时文件是明文，P5 的"明文卫生"要把它算进去。

### 17.7 随包的解码器

`scripts/build-heif-bundle.sh <输出目录>` 从源码构建，产出 `fotela-heif/`：

```
fotela-heif/
  heif-dec               libheif 的命令行解码器（MIT）
  lib/libheif.so.1       LGPL-3.0，独立的动态库
  lib/libde265.so.0      LGPL-3.0，独立的动态库
  licenses/              里面每样东西的许可全文
  MANIFEST.txt           版本、下载地址、校验和
```

- **版本**：libheif 1.23.6（就是 17.1 里测的那个版本）、libde265 1.1.3、libjpeg-turbo 3.2.1。脚本核对每个源码包的 SHA-256；这些校验和是 2026-11-25 下载时算的，只保证以后构建的是同一份东西，不代表有人审过。
- **只有 HEVC 解码**。所有编码器和其他编解码器都按名字关掉，x265 和 x264（GPL）在内；插件加载也关掉。构建机上碰巧装了什么库，不会变成依赖。
- **许可**：两个 LGPL 库保持为普通的动态库，用户可以换成同一版本的其他构建；附许可全文和源码地址。libjpeg-turbo（BSD 类许可）静态链进 `heif-dec`，用来把解出的图交回来。fotela 自己不链接其中任何一个。HEVC 的专利风险写在 `MANIFEST.txt` 里，由用户自行判断（计划 3.12）。
- **可搬动**：库的查找路径是相对的（`$ORIGIN/lib`），整个目录放到哪里都能用。
- **大小**：Linux arm64 上 3.8 MB，macOS arm64 上 2.9 MB。
- **不带外来依赖**：脚本最后逐个检查包里每个文件依赖的库，出现包内两个库和系统运行库以外的任何东西就失败。这一条是踩过坑才加的：第一次在 macOS 上构建时，`heif-dec` 悄悄链上了本机 Homebrew 里的 libwebp，换一台机器就跑不起来。
- 产物不进仓库，开发时放在 `target/heif-bundle/`。

**macOS 上验证过**（本机，macOS 27，arm64；构建用了 `brew install cmake`，用户同意后装的）：包挪到别的目录后能解已知图片；放在 `target/release/fotela-heif/` 时，`serve` 启动报告"heif-dec (included)"。

**在一台干净的 Linux 机器上验证过**（`debian:trixie-slim`，没有装任何解码器、libjpeg 或 libheif）：把 fotela 和 `fotela-heif/` 放在同一个目录，导入一个 HEIC，`serve` 启动时报告"heif-dec (included)"，缩略图接口返回 JPEG；把 `fotela-heif/` 挪走后报告没有解码器，显示占位格。`ldd` 显示 `heif-dec` 只依赖包内的两个库和系统的 C/C++ 运行库。

---

### 17.8 色彩描述文件跟着缩略图走（2026-11-25）

OpenSpec 变更 `embed-heic-colour-profile`。缩略图把原图的 RGB ICC 描述文件原样嵌进 JPEG，像素值不转换；浏览器会按它来显示。

- **附上，不转换。** 转换到 sRGB 会丢掉广色域，还要直接依赖一个色彩管理库（`moxcms` 已经随 `image` 在依赖树里，所以并不是"新增依赖"的问题，用户知道这一点后仍然选了附上）。附上的代价是每张 Display P3 缩略图多 548 字节。像素不变这一点也让"改动前后逐张比对像素"成为可能。
- **一条路径。** 解码得到"像素 + 可选的描述文件"（`thumb.rs` 的 `Picture`），缩放和转正只动像素，编码时附上。内置的 JPEG、PNG、WebP 从各自的解码器取；HEIC 从 `heif-dec` 写出的 JPEG 里取，不自己去读 HEIC 容器里的 `colr`。
- **只附 RGB 的描述文件**（`icc.rs`）：至少 128 字节、偏移 36 处是 `acsp`、偏移 16 处的色彩空间是 `RGB `。灰度和 CMYK 的图会被解成 RGB 像素，原来的描述文件说的就不是这些像素了，所以不附；读不出来的也不附，缩略图照常生成。
- **内存上限不变。** 为了先拿描述文件再读像素，解码改走 `into_decoder()`；它不像 `ImageReader::decode()` 那样先按总字节数检查上限，所以代码里自己补了这一步，有测试守着。JPEG 的描述文件读取在防崩溃的保护之内，读取出错按"没有描述文件"处理。
- **带不了描述文件的解码器，出的缩略图不留**（用户定）。退路上的 ffmpeg 交出的是 PPM，没有地方放描述文件。这样的缩略图照样显示，但标为临时的（`provisional`）：不写进 `derived/`，响应 `no-store`、没有 `ETag`、不回 304。判断的是解码器的种类，不是"这张图有没有描述文件"：没有 ICC 的 HEIC 经 `heif-dec` 解出来是正常缓存的。代价是在退路上每次查看都要重新解码。
- **自检不看描述文件。** 那张已知答案的图本身没有 ICC；带描述文件的是另一张合成图 `assets/display-p3.heic`。
- **`THUMB_VERSION` 从 1 到 2。** `derived/` 里 `-v1-` 的目录不再被读到，可以删。

验证（本机，随包的解码器）：验收库 40 个 HEIC 的两档缩略图共 80 张，全部嵌有名为 Display P3、548 字节的描述文件；解码后的像素与改动前逐张相同（80/80）。608 个 JPEG 里 8 个自带描述文件（3 个 Display P3，5 个 sRGB），它们的两档缩略图嵌的是同样的字节；其余 600 个没有，缩略图也没有。PNG 和 WebP 的描述文件在 `image` 0.25.10 里都能读到，有测试。

Linux（arm64 Debian 13 容器，`FOTELA_TEST_HEIF="heif-dec=works,ffmpeg=refused"`）：Debian 自带的 `heif-dec` 同样把描述文件写进 JPEG（合成图上是 536 字节），缩略图正常缓存；那里的 ffmpeg 7.1 过不了自检，所以临时缩略图那条路在容器里没有测到，它是在本机用 ffmpeg 9.1 测的。两边都是 113 个测试通过。

## 18. DNG 的缩略图（2026-11-25 实现）

OpenSpec 变更 `add-dng-thumbnails`，2026-11-25 经 PR #1 合入 `main`。DNG 的缩略图由随 `fotela` 一起发布的辅助程序 `fotela-raw` 生成。

### 18.1 测了什么

验收库里有 206 个 DNG，全是一加 A5010，未压缩，没有内嵌预览图；方向 1 有 22 个，3 有 105 个，6 有 79 个。

- 索引里记的尺寸是整个传感器（4656 × 3496），显影后的图是默认裁剪（4640 × 3480）。
- 一次显影约 0.2 秒；**峰值内存约 750 MB**（`rawler` 用 32 位浮点）。`serve` 同时最多解 8 张（每核一张），一屏 DNG 原本可能短时间占到约 6 GB，所以**同一进程里最多同时跑 2 个 `fotela-raw`**（`raw.rs` 的 `MAX_DEVELOPING`，2026-11-25），约 1.5 GB；多出来的调用排队等。排队的 DNG 请求仍占着 `serve` 的解码名额，同一屏的 JPEG 会因此慢一些；浏览器对同一主机本来也只开 6 个连接。名额在读入原图之前取、在解出输出之后还，读进内存的原图也算在里面。有测试守着（`no_more_than_max_developing_helpers_run_at_once`，去掉限制时它失败）。
- `rawler` 不做降噪，用的是自己的色调曲线。

### 18.2 定下来的做法

- **辅助程序是工作区成员**：`crates/fotela-raw`，只有程序没有库。`fotela-raw develop` 从标准输入读整个 RAW 文件，向标准输出写二进制 PPM（P6，8 位 sRGB，已应用默认裁剪，**没有转正**）；退出码 0 成功，1 失败（stderr 一行，stdout 为空），2 用法错误。`fotela-raw --version` 打印版本。用 `rawler` 0.8.0（LGPL-2.1）。`cargo build` 把它放在 `fotela` 旁边（`target/<profile>/`），没有单独的构建步骤。
- **走管道，不落盘**：原图从内存写进辅助程序的标准输入，**磁盘上没有明文副本**（HEIC 用临时文件，这里不同）。
- **输出原尺寸，由已有的代码缩小**：辅助程序只负责显影；缩放和编码仍走 `thumb.rs`，输出按和其他格式一样的 1 GiB / 4 万像素上限解码。
- **方向只转一次，按 sidecar**：和 JPEG 一样，和 HEIC 不同。
- **不核对"解出来的尺寸等于记录的尺寸"**：索引里是整个传感器，显影后是默认裁剪，两者本来就不同。
- **不嵌色彩描述文件，缩略图从不是临时的**：输出就是 sRGB。
- **`THUMB_VERSION` 仍是 2**：这之前所有 DNG 都返回 404，而 404 不缓存（核对过：改动前 `derived/` 里没有任何 DNG 的缩略图）。
- **只有一个候选**（`crates/fotela-media/src/raw.rs`）：设了 `FOTELA_RAW_DIR` 就只看那个目录，不再退回别处；没设就看可执行文件旁边；**从不找 `PATH`**。（cargo 自己的测试程序在 `target/<profile>/deps/` 或 `target/<profile>/build/<包>/<哈希>/out/` 下，"旁边"指 `target/<profile>/`。）
- **用之前先自检**：整个进程第一次用到时，要把 `assets/quarters.dng` 显影成恰好 120 × 80、蓝红黄绿四个象限（每通道容差 48）；过不了，DNG 就显示占位格。
- **限制**：超过 512 MiB 的文件不启动辅助程序直接拒绝；60 秒后杀掉。
- **许可**（用户 2026-11-25 同意）：`deny.toml` 给 `rawler`（LGPL-2.1）、`alloc-no-stdlib` 和 `alloc-stdlib`（BSD-3-Clause，经 `jxl-oxide` 引入）开了按 crate 的例外，并加了一条禁用规则，只有 `fotela-raw` 能依赖 `rawler`；核对过，把 `rawler` 加到 `fotela-media` 里 `cargo deny check` 就失败。`rawler` 的可选网络功能带的 `ureq` 不在 `Cargo.lock` 里。`fotela-raw` 自己的源码仍是 "MIT OR Apache-2.0"；编出来的可执行文件随 `crates/fotela-raw/LICENSE-LGPL-2.1` 和 `crates/fotela-raw/NOTICE` 一起发布。
- **`serve` 启动时打印** `DNG photos are developed by fotela-raw (included)`，或者一行说明找不到、显示占位格。
- **合成样本** `crates/fotela-media/assets/quarters.dng`（26 KB）：由 `testkit::raw_dng` 生成，未压缩 16 位 RGGB，传感器 136 × 96，默认裁剪 120 × 80，颜色矩阵让相机空间就是线性 sRGB；有一个测试保证仓库里的文件和生成器的输出一致。
- **代价**：`Cargo.lock` 从 164 个包涨到 239 个（多 75 个）。本机（M 系列，macOS）干净的 release 构建，之前 29 秒，现在 41 秒（CPU 时间 173 秒到 291 秒）。`fotela-raw` 的 release 可执行文件 9.3 MB。

### 18.3 验证

- 自动测试：`FOTELA_TEST_RAW=works` 把"没有辅助程序"变成失败；CI 在三个平台都设了它，所以 RAW 是 CI 里第一条真正跑到的外部解码器路径（2026-11-25 PR #1 的 CI 在三个平台上都跑到并通过，其中 Windows 是第一次）。不设它而又没有辅助程序时，测试打印 `NOT TESTED`（在干净的 target 目录上核对过：单独跑 `cargo test -p fotela-media` 不会构建辅助程序）。
- Linux（arm64，HANDOFF.md 里的 OrbStack 容器），`FOTELA_TEST_RAW=works`：fmt、clippy 和全部测试通过，DNG 的测试报告 `fotela-raw (included)`。
- 验收库（本机）：206 个 DNG 的两档缩略图全部返回 200；412 张 JPEG 都没有 ICC 描述文件，长边分别是 256 和 1440，高大于宽的恰好是方向为 6 的那 79 张。一次一个请求填满 256 这一档：206 张共 45 秒（每张约 0.22 秒）；第二遍走缓存，412 张共 0.27 秒。`originals/` 和 `meta/` 不变（名字、大小、修改时间），`index.db`（连同 -wal/-shm）逐字节相同，`verify --full`：918 个 sidecar，0 个错误，0 个警告。
- 与 Quick Look 的缩略图（`qlmanage -t -s 1440`）在四种旋转下比较：**文件要求的那个旋转在 206 张上都得分最高**；最好的错误旋转最多 0.445。
- **SSIM 没有达到任务定的 0.9。** 绝对值比原型报的低：两边都缩到 512 × 512、RGB，最低 0.855，中位数 0.894（206 张里 138 张低于 0.9）；在缩略图自己的 1440 尺寸、灰度下，最低 0.829，中位数 0.875，最高 0.934。方向是明确的；颜色和影调离苹果的渲染有多近，要用户自己看（`rawler` 不做降噪，用自己的色调曲线）。**还没有人看过这些画面。**
- 原型的 0.93–0.96 是不是因为比较的尺寸小？试过，不是。两边压扁到同样的正方形、RGB：

  | 比较尺寸 | 对的旋转：最低 / 中位数 / 最高 | 低于 0.9 | 错的旋转：最低 / 中位数 / 最高 |
  |---|---|---|---|
  | 512 × 512 | 0.855 / 0.894 / — | 138 | — / — / 0.445 |
  | 128 × 128 | 0.864 / 0.900 / 0.934 | 102 | 0.003 / 0.138 / 0.310 |
  | 64 × 64 | 0.853 / 0.901 / 0.935 | 99 | 0.000 / 0.097 / 0.253 |
  | 原型（6 个文件） | 0.93–0.96 | — | 0.67–0.81 |

  缩小以后对的旋转只升到 0.90 左右，错的旋转反而降得更低；原型里错的旋转得 0.67–0.81，说明它的比较方法几乎分不出转没转，和这里的不是一回事，方法已无从复原。64 × 64 下 ffmpeg 对 22 次比较没给出分数，全是错的旋转，不影响上表。缩到 64 × 64 仍有一半左右低于 0.9，差别更像是色调和颜色的渲染不同，而不是噪点或细节。0.9 这条线来自一个复原不了的方法，不宜当作通过与否的标准；要用户自己看。

### 18.4 没做的和未决的

- 只测了一款手机的 DNG；别的相机的 DNG 没有测过。
- CR2 和 ARW 的导入没做（用户 2026-11-25 定：只有一个真正的 CR2，不够用来核对永久路径和日期）。Takeout 里 `.CR2`/`.ARW` 文件的实情见第 15 节第 5 条。
- 没有 `--max-edge` 之类的参数让辅助程序直接出缩小的图。
- **峰值内存乘并发**：约 750 MB 乘最多 8 路，一屏 DNG 可能短时间约 6 GB。没有改，留给用户定。
- ~~没有人看过显影后的画面~~ 用户 2026-11-25 看过：颜色发灰，见 18.5。没有人在真的 Windows 机器上用过。
- 发行打包（P7）必须把 `fotela-raw` 连同 `LICENSE-LGPL-2.1` 和 `NOTICE` 一起带上。

### 18.5 色调（2026-11-25，OpenSpec 变更 `dng-tone-curve`）

用户在网页上看了 DNG 的缩略图：发灰。原因：`rawler` 的 `RawDevelop::default()` 只做缩放、去马赛克、白平衡、相机矩阵到 sRGB、sRGB 伽马，**没有色调曲线**，也不读 `BaselineExposure`；结果在色度上是"对的"，但看起来暗部发灰、反差低、颜色淡。206 张一加 5T 的 DNG 是 Android 写的：没有内嵌预览、色调曲线、`BaselineExposure` 和相机描述文件，有 `OpcodeList2`（Android 里通常是镜头阴影的 GainMap，`rawler` 不执行）。

**现在的做法**（`crates/fotela-raw/src/main.rs`）：按默认步骤显影但去掉最后的 `SRgb`，得到线性 sRGB；然后每个通道各自：

1. 乘 `2^(EXPOSURE_EV + BaselineExposure)`（文件里的 `BaselineExposure` 不在 −4..4 之内的当 0）；
2. 减去黑点 `BLACK_POINT` 再拉回 0..1：`(v − b) / (1 − b)`，截到 0..1；
3. 标准 sRGB 传递函数；
4. 归一化的 logistic S 曲线 `s(x) = (σ(k(x−p)) − σ(−kp)) / (σ(k(1−p)) − σ(−kp))`，0 还是 0，1 还是 1；
5. 四舍五入到 8 位。

常数是自己定的（用户定：不抄 Adobe DNG SDK 的默认曲线，免得有许可问题）。先按"接近苹果的渲染"（用户定）调出 `EXPOSURE_EV` 0.4、`BLACK_POINT` 0.01、`CONTRAST` 4、`PIVOT` 0.35；用户在网页上看了，**觉得过曝**，于是 `EXPOSURE_EV` 改成 0，其余不变（用户 2026-11-25 定）。量下来 Quick Look 自己就很亮：40 张样本里它有 15.5% 的像素到顶，我们 +0.4 EV 时 17.8%，0 EV 时 13.8%；改动前 `rawler` 的默认渲染已有 12.8%，就是传感器本身过曝的部分，曲线救不回来，再往暗调只会把过曝的天空变成灰的。黑点是调的时候加的：只有三个常数时，最暗处总比 Quick Look 高 5–13 级，压下去的组合饱和度都超过 120%。

**怎么调的**：206 张按路径排序，单数的 103 张用来调，双数的 103 张只用来核对。参照是 Quick Look（`qlmanage -t -s 1440`），都缩到 512 宽，用 ffmpeg `signalstats` 比亮度（YAVG）、10% 分位（YLOW）、最暗（YMIN）、饱和度（SATAVG），灰度 512 × 512 比 SSIM，方向按导入时记的方向（找出来的最佳方向与 sidecar 里的 105 / 79 / 22 张完全一致）。两轮网格共 129 组。只看数字，没有画面进入会话。

| 与 Quick Look 比 | 改动前（103 张核对用的） | +0.4 EV（103 张核对用的） | **0 EV，最终**（40 张样本） |
|---|---|---|---|
| 灰度 SSIM 中位数（最低） | 0.904（0.858） | 0.991（0.964） | 0.974（0.934） |
| 平均亮度之差 | −24.5 | −1.0 | −14.4 |
| 10% 分位之差 | −9.7 | +0.9 | −12.0 |
| 最暗处之差 | +9.1 | −1.5 | −4.4 |
| 饱和度（Quick Look = 100%） | 88% | 111% | 110% |

后两列是真实的 `serve` 出的 1440 缩略图。最终版比 Quick Look 暗约 0.4 档，是有意的。

调参用的一组数（先把线性数据缩小再上色调）与真实流程（全尺寸上色调、再缩小、再编码 JPEG）在单张上核对过，相差不到 1.5 级。两个量法上的坑：ffmpeg 的 `lutrgb` 默认把 16 位输入先转成 8 位；全范围的 JPEG 和 PNG 的 `signalstats` 刻度不同（0–255 对 16–235），要先转成同一种格式再比。

- 自检用的 `assets/quarters.dng` 四个象限的颜色重新量过：蓝 [62, 62, 242]、红 [242, 62, 62]、黄 [238, 238, 62]、绿 [62, 229, 62]（容差仍是 48）。
- `THUMB_VERSION` 从 2 改成 3（用户定）：所有缓存的缩略图在第一次看时重做，非 DNG 的字节不变。
- 验收库（+0.4 EV 那一版；0 EV 时重做了一遍，用户看过）：206 张 DNG 的两档缩略图 412 张都是 JPEG、都可长期缓存、都不带 ICC，中位数 0.4 秒一张；之后 `originals/` 和 `meta/` 的文件清单、大小、修改时间都没变。
- 没做：镜头阴影（GainMap，先要单独量）、文件自带的 `ProfileToneCurve` 和查找表、降噪。

## 19. 视频的缩略图（2026-11-25 实现）

OpenSpec 变更 `serve-originals-and-video`。计划里视频缩略图原本靠"可选的外部 ffmpeg"（D9），这和"用户不需要自己装任何东西"冲突；用户 2026-11-25 定：随 fotela 发布一个只做解码的 LGPL ffmpeg，当独立程序调用，与 HEIC 的做法一样。

### 19.1 定下来的做法

- **候选**（`fotela-media/src/video.rs`）：设了 `FOTELA_VIDEO_DIR` 时只用那个目录里的 `ffmpeg`，不管它在不在（这样测试指一个空目录就能安排"没有解码器"，不受本机装了什么的影响）；没设时先找可执行文件旁边的 `fotela-video/ffmpeg`，再找 `PATH` 上的 `ffmpeg`。第一个过了自检的在整个进程里使用。HEIC 仍用自己的候选，随包的视频 ffmpeg 不给它用（它交不出色彩描述文件）。
- **自检用的已知片子** `assets/quarters-sideways.mov`（4 KB）：H.264，3 秒，存成 96 × 64、带转 90 度的显示矩阵，转正后 64 × 96；前半秒全灰，之后四个象限四种颜色；只有开头一个关键帧。要求 1 秒处那一帧尺寸对、四个象限颜色对。不按旋转转的解码器给出 96 × 64，只跳到关键帧的给出灰色，都不用。它不说明 HEVC 等别的编码：缺了某种解码器的，那种文件就是占位格，这是对的结果。所有合成片子由 `assets/make-clips.sh` 生成，见 `assets/README.md`。
- **取哪一帧**：1 秒处；索引里记的时长不到 2 秒的取一半处；时长不知道的取开头；所取时刻没有画面时再取一次开头。规则固定，缩略图的字节只取决于原图和 `THUMB_VERSION`；改这条规则就要把 `THUMB_VERSION` 加一。`THUMB_VERSION` 这次仍是 2：视频以前一律 404，404 从不缓存，所以没有旧缓存要作废。
- **给 ffmpeg 的参数**（不经 shell）：
  ```
  -hide_banner -nostdin -nostats -loglevel info -y
  -protocol_whitelist file -ss <秒，三位小数> -i file:<输入>
  -map 0:v:0 -an -sn -dn -frames:v 1 -pix_fmt rgb24 -c:v ppm -f image2pipe file:<输出>
  ```
  `-ss` 放在 `-i` 前面是精确定位（解到那一刻，不是停在最近的关键帧）。旋转交给 ffmpeg（它的默认行为），**sidecar 里的方向不再施加**，与 HEIC 相同。结果写成临时目录里的 PPM（与 `heif.rs` 调 ffmpeg 的方式相同），stderr 写进同一个目录。60 秒超时后杀掉。
- **原图先拷到临时目录**：MP4/MOV 的索引常在文件末尾，ffmpeg 要能随机读，管道不行，存储层又不给路径。每档尺寸拷一次。**超过 4 GiB 的视频不出缩略图、也不拷**（用户 2026-11-25 定）：`video::frame` 先量长度，超了直接拒绝，网格里是占位格，视频照样能放能下载。
- **HDR 不出图**：HLG 或 PQ 的视频不做色调映射直接转出来是灰蒙蒙的，"要么对、要么没有"。判断依据是 ffmpeg 在 stderr 里对**输入**流的描述行（`Video:` 那一行出现 `arib-std-b67` 或 `smpte2084`）；输出部分的那一行会重复同样的标记，所以只看 `Stream mapping:` / `Output #` 之前的行（审阅时发现并改正）。有一个标了 HLG 的合成片子守着这条：ffmpeg 的措辞要是变了，测试会失败而不是跳过。验收库的 13 段视频都不是 HDR，这条只在合成样本上测过。
- **缩略图不带色彩描述文件，也不是临时的**：照常缓存，照常 `immutable`。
- **启动时说明**：`serve` 打印 `Video thumbnails are made by ffmpeg (included)` 或 `... (found on this computer)`，没有可用的就打印 `Video tiles will show a placeholder: ...; videos still play`。
- **测试说明测到了什么**：`FOTELA_TEST_VIDEO` 的写法与 `FOTELA_TEST_HEIF` 相同（`included=works,ffmpeg=works`）。依赖解码器的测试打印用的是哪一个，没有时打印 `NOT TESTED`；变量里写了 `works` 却什么也没测到时测试失败。

### 19.2 随包的解码器

`scripts/build-video-bundle.sh <输出目录>` 生成 `<输出目录>/fotela-video/`：一个静态链接的 `ffmpeg`、`licenses/`（LGPL-2.1 全文、FFmpeg 的 `LICENSE.md` 和 `CREDITS`）、`MANIFEST.txt`（来源地址、sha256、configure 参数、专利提示）。源码是 FFmpeg 9.1 的发布包，sha256 `1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433`（2026-11-25 下载时记下）。configure：

```
--disable-everything --disable-autodetect --disable-network --disable-doc
--disable-debug --disable-shared --enable-static --disable-programs --enable-ffmpeg
--disable-avdevice --disable-swresample --enable-avformat --enable-avcodec --enable-avfilter --enable-swscale
--enable-protocol=file,pipe --enable-demuxer=mov,matroska,avi
--enable-decoder=h264,hevc,mjpeg,mpeg4,h263,vp8,vp9
--enable-parser=h264,hevc,mjpeg,mpeg4video,h263,vp8,vp9 --enable-bsf=vp9_superframe_split
--enable-filter=buffer,buffersink,format,null,scale,trim,setpts,transpose,hflip,vflip,rotate
--enable-encoder=ppm --enable-muxer=image2pipe
```

没有 `--enable-gpl`、`--enable-version3`、`--enable-nonfree`；脚本检查 configure 报出的许可是 "LGPL version 2.1 or later"，不是就失败。脚本最后检查可执行文件只依赖系统的 C 运行库（macOS 上另有 libavutil 无条件链接的 CoreFoundation、CoreVideo、CoreMedia 三个系统框架，每台 Mac 都有），并检查 `ffmpeg -protocols` 只列出 `file` 和 `pipe`。整个可执行文件是 LGPL-2.1-or-later，与 fotela 只是"一个程序启动另一个程序"的关系，没有任何部分链接进 fotela。H.264、HEVC、MPEG-4 Part 2、H.263 在一些国家有专利问题，清单里写明了。AV1 没有：ffmpeg 自带的 AV1 解码器要硬件。

| 构建 | 结果 |
|---|---|
| macOS 27（arm64） | 32 秒；`ffmpeg` 6.4 MB；拷到别的目录后照样过自检，六种编码的合成片子都解对 |
| Linux（arm64 容器，Debian 13） | `ffmpeg` 7.3 MB，只依赖 `libc.so.6`、`libm.so.6`；带它跑全部测试通过；在什么都没装的 `debian:trixie-slim` 里把 `fotela` 和 `fotela-video/` 放在一起，`serve` 报 `ffmpeg (included)`，视频格子是 JPEG |
| Debian 13 自带的 ffmpeg 7.1 | 过了自检，六种编码都解对（与 HEIC 不同） |

### 19.3 验证

- 自动测试从 137 个增加到 182 个（另有一个默认不跑的 `equivalence`）。macOS 上分别用随包的解码器和 Homebrew 的 ffmpeg 9.1 各跑一遍，Linux 容器里用随包的跑一遍，全部通过。
- 验收库的 13 段视频（11 段 H.264、2 段 HEVC；MOV 6、3GP 6、MP4 1）：26 张缩略图都是 JPEG、都不带 ICC；两段带 -90 度旋转的 HEVC 出来是竖的；第一次生成 256 那一档，最小的 1.0 MB 用 0.05 秒，最大的 166 MB 用 0.24 秒（含拷贝；临时目录的占用是一份原文件）。按这些数字，"取一帧出两档"（设计决策 8 的下一步）现在不需要。
- 与本机 ffmpeg 9.1 在同一时刻取的帧比 1440 那一档的 SSIM：最低 0.907，中位数 0.979，13 段里有 2 段低于计划的 0.95。最低的那段（1 秒长、1080p、细节极多）与 0.5 秒那一帧得 0.907，与前后其他时刻都只有 0.67 左右，说明取的帧是对的；同一帧用两种缩放方法互比也只有 0.68，差别来自缩放和 JPEG 压缩，不是取错了帧。所以对这类片子 0.95 不是可靠的判据，判据应当是"要求的那一刻得分最高"。
- 之后验收库的 `originals/`、`meta/`、`index.db` 都没变，`derived/` 只多了这 26 张。

### 19.4 没做的

- 转码（浏览器放不了的就是放不了）、HDR 的色调映射、AV1、MTS/MPG/WMV 的导入、悬停预览和动图缩略图、预生成。
- Windows 的解码器包、x86_64 的包、签名：P7，与 HEIC 一样。CI 里没有视频解码器，那里的视频缩略图测试什么都没证明；`/o/`、范围和网页的测试不需要外部程序，三个平台都跑。
- 没有人看过真实视频的缩略图画面，也没有在 Safari 里试过播放。
- 解码时写到临时目录的是明文，P5 的"明文卫生"清单要算上它（与 HEIC 相同）。

## 20. 从 Takeout 补元数据与时区（2026-11-25 实现）

OpenSpec 变更 `takeout-metadata`。第 15 节说过：没有日期的照片在真实图库里占比不小（验收库 918 个里 227 个），要按 Takeout 的 JSON 补时间，写成日志里的操作，不改路径。这一节做的就是这件事，外加说明、地点和收藏。

### 20.1 两个命令

- `fotela takeout <目录> --library <slug> [--apply] [--json]`：读一个 Takeout 导出目录，把库里已有资产缺的东西补上。**默认只演练**，加 `--apply` 才写；**从不写 `<目录>`**。
- `fotela time-zone <IANA 时区> --library <slug> [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--apply] [--json]`：把上一个命令以 UTC 记下的拍摄时间换成某个时区的当地时间。也是默认只演练。

两者都以写入者身份打开数据目录（演练也一样，这样演练看到的就是 `--apply` 会看到的状态）；`serve` 运行时它们以"目录在用"退出。所有改动都走已有的日志操作，第 11 节一项没动：`field.set`（`captured`、`description`、`gps`）、`favorite.set`、`tag.add`、`tag.remove`，actor 分别是 `takeout` 和 `time-zone`。撤销就是 `field.clear`、`favorite.set false`、`tag.remove`。

### 20.2 文件怎么对上资产，JSON 怎么对上文件

- **对资产**：先按"导入时的文件名 + 大小"在索引里找主文件，找到候选才算内容哈希（BLAKE3），哈希相同才算同一个资产。名字大小都对不上的文件不读内容，所以 97 GB 的 Takeout 大部分不用读。Live Photo 的视频那一半对不上任何主文件，算作"不在库里"。
- **对 JSON**（同一目录内，依次尝试）：`<名>.json`；`<名>.supplemental-metadata.json`；重复件 `<主干>(<k>).<扩展名>` 用 `<主干>.<扩展名>(<k>).json`；`-edited` 副本用原件的 JSON；Google 把长名字截短的 JSON——去掉 `.json` 后至少 30 个字符、是文件名的前缀、且它的 `title` 正是这个文件名，并且只有一个这样的。相册的 `metadata.json` 永远不是。这些规则是照着用户 Unraid 上的 Takeout 量出来的：26 380 个媒体文件里 23 303 个是 `<名>.json`、1 454 个是重复件、100 个是截短的名字、1 169 个是 `-edited` 副本、354 个没有 JSON。
- **同一张图出现多次**（年份文件夹和相册文件夹各一份）：按相对路径的字节序处理，第一个有 JSON 的那份决定，后面的算"已决定"。没有 JSON 或 JSON 读不了的那份不算决定，后面的副本还能决定。

### 20.3 记什么、什么时候记

只补资产没有的值，EXIF 和人手设过的值一律不动，收藏只会打开不会关掉：

| 字段 | 什么时候记 |
|---|---|
| 拍摄时间 | 资产完全没有拍摄时间，JSON 的 `photoTakenTime` 存在、在 1970 年之后、且不等于 `creationTime`（相等说明那是上传时间，验收库里 384 张有相机日期的照片没有一张相等，没日期的里面相等的很多）。记成 UTC，`offset_min` 为 0，并先打上标签 `time zone unknown`（先打标签再写时间，中断时不会留下没有标记的 UTC 时间）。拍摄时间与上传时间相差不到 24 小时的，再打一个 `date near upload`（用户 2026-11-25 定：照样记，但标出来，好一起认出、一起清掉） |
| 说明 | JSON 的 `description` 去掉首尾空白后不为空，资产没有说明 |
| 地点 | `geoData` 不是 0,0、在范围内，资产没有地点 |
| 收藏 | JSON 写着 `favorited: true`，资产还不是收藏 |

**为什么记 UTC 而不猜时区**（用户 2026-11-25 定）：`photoTakenTime` 是一个时刻，不带时区；验收库里有相机时间的照片，EXIF 本地时间比 Google 的 UTC 慢 6 小时的 203 张、慢 4 小时的 180 张，像是一个有夏令时的时区，相机自己从不记偏移。固定一个偏移会让一部分照片错。所以先老实记 UTC、打上标记，由人选时区。

**选时区的提示**：报告里按月列出这一次打了标记的资产数，以及同一个月里"既有 EXIF 时间又有 Google 时间"的照片最常见的差值（只取 15 分钟的整数倍、不超过 ±14 小时，这样会去掉验收库里那台时钟被重置过的相机）；那个月没有样本时借最近的一个月，并写明借的是哪个月。提示只是提示，什么也不改。

### 20.4 时区换算

`time-zone` 处理带 `time zone unknown` 标签、拍摄时间偏移为 0、UTC 日期在 `--from`..`--to` 之内的资产：把记下的时间当 UTC 时刻，查这个时区在那一刻的偏移（所以夏令时各按各的），写成 `{"local": 当地时间, "offset_min": 偏移}`，再去掉标签。偏移不为 0 的（有人改过）不动，算"之后被改过"。换完时间、还没去掉标签就中断的，下次能认出来（偏移正是这个时区在那一刻的偏移），只去标签。时区名不在数据库里的，在做任何事之前以退出码 2 拒绝。

偏移保留在记录里，因为它是确知的。库里其余照片没有偏移、排序时把本地时间当 UTC，所以换算过的照片和同一天相机记的照片之间可能差几个小时的顺序。这一点接受。

**时区数据**：`jiff` 1（Unlicense OR MIT），只开 `std` 和 `tzdb-bundle-always`，IANA 时区数据库编进可执行文件，不读操作系统的时区文件、不联网，所以各平台结果一样。先选的是 `chrono-tz`，它被 RustSec 标为无人维护（RUSTSEC-2026-0555，所有版本），`cargo deny` 不通过，用户 2026-11-25 改选 `jiff`。新增 6 个 crate（`jiff`、`jiff-core`、`jiff-static`、`jiff-tzdb`、`portable-atomic`、`portable-atomic-util`），许可都在白名单里，`deny.toml` 不用改。`jiff-tzdb` 不说它带的是哪一版 IANA 数据，所以报告只说时区数据来自编进 fotela 的数据库，版本以 `Cargo.lock` 里那个 crate 的版本为准。

### 20.5 验证

- 自动测试：索引查询 3 个、JSON 解析与配对 7 个（逐条规则的表格、截短名字的 30 字符边界）、`takeout` 端到端 14 个、`time-zone` 9 个、命令行 10 个（含 `serve` 运行时拒绝、人读的报告逐行）。
- 验收库（在它的 APFS 克隆上跑，验收库本身没动；Takeout 是 `src1/`，只有 470 个 JSON）：958 个媒体文件里 957 个对上资产，399 个没有 JSON；演练与 `--apply` 的计数相同：拍摄时间 42 个记下（全部在上传时间一天之内，都打了 `date near upload`）、386 个本来就有、130 个只有上传时间；说明 0（没有一个 JSON 有说明）、地点 0 个新增（55 个本来就有）、收藏 0。日志多了 126 条（两种标签各 42、拍摄时间 42），actor 都是 `takeout`；再跑一次什么也不记。`originals/`、`meta/<库>/assets` 和 `src1/` 的文件清单、大小、修改时间都没变，`verify --full` 零错误零警告。42 个都落在 2014 年 6 月，那个月没有样本，提示借了 2018 年 8 月的 −04:00（177 张）。这 42 张是一次扫描的时间（一小时之内、当天上传），不是拍摄时间——这正是 `date near upload` 要标出来的。
- `time-zone America/New_York --from 2014-06-01 --to 2014-06-30`：演练 42 个要换；`--from 2014-07-01` 一个不换、42 个在范围外；换完 42 个都是 −240（6 月是夏令时），日志多了 42 条 `field.set` 和 42 条 `tag.remove`；再跑一次什么也不换；`verify --full` 仍然干净。

### 20.6 没做的

- ~~网页里选时区~~ 已做（2026-11-27，第 22 节）。
- 从 Takeout 导入文件、相册成员关系、人物、Google 的 `title`（就是文件名）、按文件名猜日期。
- 用户 Unraid 上完整的 Takeout 没有跑过；只跑过 470 个 JSON 的样本，说明、地点、收藏这三项在真实数据上一条都没记到过。

## 21. 重新抽取与图像宽高（2026-11-26 实现）

`EXTRACTOR_VERSION` 从 1 升到 2。新导入的资产直接是 2；旧的 sidecar 用新命令 `fotela reextract --library <slug> [--apply]` 重写，不加 `--apply` 只演练。

### 21.1 抽取器 2 改了什么

- JPEG、PNG、GIF、WebP 的宽高从文件头读（`image` 的 `into_dimensions`，只读头、不解码像素），与 EXIF 不同时**以文件头为准**（用户 2026-11-25 定：编辑过的照片 EXIF 里的尺寸可能是旧的）。是存储的尺寸，不按方向转。
- 其余格式不变：HEIC、AVIF 仍取 EXIF（缩略图拿它核对解码器的输出），DNG 是整个传感器，视频取容器。
- 抽取不运行任何外部程序，所以同一个文件在哪台机器上得到的 sidecar 都一样。

### 21.2 `reextract` 的规则

- 只碰 `extractor` 小于当前版本的 sidecar；更新的版本写的不碰，合并存根跳过。只改 `exif` 段和 `extractor` 字段，其余（包括不认识的键）原样保留；原图不动，路径不变。
- 先读一遍原图核对哈希，对不上的不读事实（列为 FAILED，`verify --full` 说得更多）；类型嗅探的结果与 sidecar 记的不同也不重写。
- **每次升版本能改哪些字段是写死的**（`reextract.rs` 的 `may_change`）。版本 2 只许宽高从无到有或改值。其他任何字段（拍摄时间、方向、地点……）会变的资产**留在旧版本、逐个列出**（用户 2026-11-25 定）：拍摄时间变了时间线会重排，方向变了缩略图的键会变，要人先看。有列出的项时退出码为 1。
- 崩溃：第一次重写之前放下导入用的 `.importing` 标记，索引收齐之后才删。中途死掉时，下一个写者启动时重读所有 sidecar，`serve` 在那之前拒绝启动，`verify` 报 `interrupted-import` 警告。入库只经 `fotela_index::put_sidecar`，所以重读是幂等的，日志里人的修改（比如 Takeout 补的时间）不受影响。

### 21.3 验证

- 自动测试：抽取 3 个（四种格式的文件头、文件头胜过不同的 EXIF、读不了文件头时保留 EXIF）；`reextract` 7 个（新导入是版本 2、演练不写、只改宽高和版本且保留不认识的键、第二次什么也不做、在线索引等于重建且保留日志里改过的时间、其他事实会变的被留下、原图损坏的不读）；`may_change` 的单元测试 1 个；崩溃测试在四个点杀掉进程，之后 `verify` 报警告、`serve` 拒绝启动、再跑一次就干净；命令行 2 个（演练的报告行和退出码 0、原图损坏时 `FAILED` 和退出码 1）。
- 验收库（2026-11-26，直接在验收库上跑，不是克隆；先把 `meta/` 和 `index.db` 备份在验收目录里）：演练与 `--apply` 一致，918 个 sidecar 全部重写，135 个补上宽高，0 个改值、0 个留下、0 个读不了，约 6 秒。之后 699 张静态图（608 JPEG、49 GIF、40 HEIC、2 WebP）的宽高与 `sips` 逐张相同；索引里除宽高以外的列、`blob` 和 `asset_field` 表与之前相同，日志不变，原图的清单（路径、大小、修改时间）不变，`verify --full` 零错误零警告。

### 21.4 没做的

- HEIC 的 `ispe`（没有 EXIF 尺寸的 HEIC 仍然没有宽高；验收库的 40 个都有）、AVIF。
- 网页还不用宽高（网格仍是正方形裁切）。

## 22. `serve` 写日志：写接口与网页里选时区（2026-11-27 实现）

OpenSpec 变更 `serve-write-ops`。到第 21 节为止 `serve` 是只读的；人做的决定（标签、相册、收藏、改字段、回收站）在日志里都有操作，但只有 `fotela debug op` 够得着。这一节让运行中的服务端成为唯一的写者。（2026-11-28 这条规则又添了第三样：从监视目录导入，见第 26 节；同一天的第四样是账号文档，见第 27 节。）"`serve` 只读"这条规则由用户 2026-11-27 同意替换成："`serve` 只写两样东西：经写入线程写日志，往 `derived/` 写缩略图。"没有碰第 11 节：只记已有的操作，记录的字节与以前逐字节相同。

### 22.1 定下来的做法

- **服务端就是写者**。`serve` 用 `Instance::open` 打开：拿独占锁，启动时做和任何写命令一样的恢复（可能重建索引，可能把中断的清除做完、删掉文件），并把恢复做了什么打印出来。所以它运行期间，别的命令一律以"目录在用"退出，**包括 `verify` 和 `status`**（以前可以并存；用户接受，定时校验留给 `export-restore-and-scrub`）。锁不记谁拿着，所以"目录在用"的提示对谁都加同一句：运行着的 `fotela serve` 会一直占着它。
- **成组提交是唯一的提交路径**（`Instance::submit_group`，`fotela-core/src/ops.rs`）。同一个库的若干操作：开一个数据库事务；逐个检查幂等编号（库里已有的、或本组前面出现过的，都算重复，返回原来的序号）、校验、分配序号、用 `apply_record` 应用，后一个看得见前一个的结果（所以"建相册"和"往里加照片"可以在同一组）；被拒的那个还什么都没写，不占序号，不影响别的；然后**一次**日志追加（一次刷盘）；删掉被清除资产的文件；提交事务；段满了就封口。`Instance::submit` 是只有一个操作的组，所以命令行和服务端走的是同一段代码，`equivalence` 测试里随机成组。追加之前崩溃：什么都没留下。追加之后、提交之前崩溃：下次启动补应用，和以前的 `op.appended` 是同一种情况。
- **一组跨了段，就按段分几次追加**，所以段的边界与逐条提交时完全一样（测试：成组与逐条写出的日志文件逐字节相同）。段已满但没封口时（追加之后、封口之前崩溃会留下这种状态），下一组仍然先记一条再封口，和以前一样。
- **不设定时器**。写入线程（`fotela-core/src/writer.rs`）独占 `Instance`：取一个请求，再把此刻已经排着的都取走（最多 1024 个），每个库调一次 `submit_group`，分别答复。单独来的一个操作立刻刷盘，不等别人；并发时，在上一次刷盘期间到的请求自然合成下一组。v0.1 的"5 毫秒窗口"没有采用（用户 2026-11-27 定）。
- **出错就停**。日志写不进去、索引提交不了、日志在脚下被动过：写入线程答复等着的请求，之后一概拒绝（"the writer has stopped"），`serve` 打印错误并以状态 1 退出，由下次启动做恢复。单个操作被拒不算，服务照常。
- **只读的一面**：`Viewer::beside(&Instance)` 不拿锁（进程自己拿着独占锁），自己开一个只读的索引连接；索引是 WAL 模式，写者提交之后读者就看得到。`Viewer::open`（拿共享锁、索引落后就拒绝）还在，给不是写者的调用方用。

### 22.2 接口

- `POST /api/v1/libraries/<slug>/ops`（2026-11-30 以前也在 `/api/libraries/<slug>/ops`），请求体 `{"op_id": "<ULID>", "op": "<操作名>", "args": {...}}`，记录的 `actor` 是 `web`（2026-11-28 起：带着登录会话的请求记 `user:<account_id>`，见第 27 节）；记录刷盘之后才答复 `{"seq", "op_id", "duplicate"}`。不是这个形状、操作名不认识、`op_id` 不是 ULID、库或资产不存在、值不合法：一律 400，什么都不记。**`asset.purge` 一律 400**（用户定：没有账号的接口上不能销毁原图；清除仍然只在命令行）。幂等只在最近 10 万条记录之内有效（`Tuning::op_window`，一直如此）。
- `GET /api/time-zones`：编进 fotela 的时区库里的全部名字。`GET /api/libraries/<slug>/time-zone`：带 `time zone unknown` 标签的资产按 UTC 月份的计数，外加时间读不出来的个数。`POST /api/libraries/<slug>/time-zone`，请求体 `{"zone", "from", "to", "apply"}`：在写入线程上跑 `fotela time-zone` 的同一段代码（`time_zone::run`），`apply` 默认为假，即演练；记录的 `actor` 是 `time-zone`，与命令行相同。`time_zone::run` 改成每 500 条记录提交一组（以前每条一次刷盘，每个资产两次）。
- **别的网站写不了**：（2026-11-28 补：自己的 `Origin` 现在是回环的那几个加上每个 `--origin`；带设备令牌的请求不查 `Origin` 和 `X-Fotela-Request`，见 28.3。）凡不是 GET / HEAD 的请求，`Origin` 必须正好是本服务自己的（`http://127.0.0.1:<端口>` 或 `http://localhost:<端口>`），必须带 `X-Fotela-Request: 1`，否则 403；`Content-Type` 必须是 `application/json`，否则 415（跨站表单发得出的类型在读请求体之前就被拒）。这三个头各只能出现一次。没有任何 CORS 许可。`Host` 的检查仍在最前面。所有拒绝的响应都带安全头（以前 `Host` 不对的 403 不带，这次补上）。
- **网页**：多了一个"Time zones"标签页，库里有带标签的资产时才出现：按月列出、选时区（名字来自服务端）、填起止日期、先"Preview"看会换多少个，再"Apply"。输入一变就得重新预览。内容安全策略没有变（网页 2026-11-30 换成了第 32 节的，做的事一样，在"More"和设置里）。通用的写接口这一轮在网页里还没有调用方（多选、相册、收藏是 `web-organise` 的事），只由对真实可执行文件的测试覆盖。

### 22.3 验证

- 测试从 247 个到 305 个，全部通过；`clippy -D warnings`、`cargo deny`、`openspec validate --strict` 通过。`equivalence` 的长跑（随机成组、301 个种子）在线索引与重建索引一致。
- 成组提交：成组与逐条写出的日志文件逐字节相同；同一个幂等编号在一组里出现两次只记一条；组里后一个看得见前一个；被拒的不占序号；段已满未封口时不会卡死（审查时发现的缺陷：第一版在这种状态下会死循环，已修并加了测试）。
- 写入线程：100 个排着的请求一次追加、序号连续；单独一个不等待；出错后一概拒绝且目录锁先放开（审查时发现第一版先叫醒等待者、后放锁，已修）。
- 写接口（对真实可执行文件）：记下的操作重建后一致；重试只记一次；别的来源、缺自定义头、重复的头、跨站表单发得出的类型、别的方法、预检请求都改不了任何东西；不是操作的一律 400；清除被拒且文件还在；多余的键被拒（`form` 写错不会变成"不限日期"）。
- 崩溃（对真实可执行文件）：服务端在追加之前被杀，什么都没记；追加之后被杀，下次启动补应用，带同一个编号重试被认出；日志写不进去时答复 500 并以状态 1 退出，库没有损坏。
- 网页：无头 Chrome 在合成库（5 张带标签的，两个月）上走了两遍：标签页出现并带计数，点月份填好起止日期，预览之前"Apply"按不了，改了日期之后又按不了，预览给出个数，应用后该月消失，换完最后一个月标签页自己隐藏并回到时间线；控制台没有内容安全策略的报错（只有故意输错时区的那个 400）。同一个库的副本用命令行换同样的范围，两边的日志记录完全相同。
- 验收库（在它目录里的两个 APFS 克隆上跑，验收库本身没动，日志仍是 0 条；只核对数字）：`takeout --apply` 后 42 个带标签，都在 2014-06；一个克隆经接口预览 42、应用 42，另一个克隆用命令行换 42；两边 210 条日志记录逐条相同（42 条 `field.set` 加 42 条 `tag.remove`，`actor` 都是 `time-zone`）；别的来源的请求 403；服务运行时 `verify` 报"目录在用"并提到 `fotela serve`；之后 `verify --full` 918 个原图 0 错 0 警告，重建前后索引的转储相同。两个克隆（`swo-a`、`swo-b`）还留在验收目录里：这台机器的安全钩子不让代理删仓库以外的目录，要用户自己删。

### 22.4 没做的

- 账号（2026-11-28 做了，见第 27 节）；监听本机以外的地址；经 HTTP 上传和导入；网页里的多选、相册、收藏；按选中的资产换时区（还没有"选中"）；经 HTTP 清除；把命令行写命令的活转交给运行着的服务端。
- `verify` / `status` 在 `serve` 运行期间不可用。
- 一次换时区会一直占着写入线程，别的写请求排在它后面。
- 没有从容退出：`serve` 被 Ctrl-C 打断等同于崩溃，没答复的请求由下次启动的恢复决定去留（已答复的都已落盘）。
- 断电下的行为没测过（崩溃测试只模拟杀进程）；Windows 只在 CI 里跑；"日志写不进去就停"的测试靠把日志文件改成只读，只在 Unix 上跑。

## 23. 合并两个资产、按内容标识符配对、放 Live Photo 的视频（2026-11-27 实现）

OpenSpec 变更 `merge-assets`。5.3 在 P0 就定了合并是什么（保留方的 sidecar 多一个 blob，被并入方的 sidecar 变成存根），重建也早就认存根；缺的是写存根的那段代码、认出"这两个是一对"的依据、以及把视频那一半放出来的路。第 11 节没有改：存根的形状是 5.3 原文，`exif.content_identifier` 是新增的可选键（`v` 仍是 1，原有的逐字节测试不变，另加一个钉住新键的测试）。

### 23.1 合并

- **`fotela merge <保留方> <被并入方> --library <slug> [--apply]`**，不加 `--apply` 只说会做什么。**只合并一张图片加它的一段视频**：保留方的主文件是图片且还没有视频那一半，被并入方恰好是一个视频文件；别的组合（两张图、已有视频的图、在回收站里的、已经并掉的）一律拒绝，什么都不写。导入时"不超过 5 秒"的规则这里不用：人点名的两个资产，或带同一个标识符的两个文件，比时长可靠。
- **合并是导入器的动作，不写日志**（用户 2026-11-27 定）。两个 sidecar 就是全部记录：保留方的 `blobs` 末尾多一项，是被并入方那一项原样照抄、只把 `role` 改成 `live_video`；被并入方的键上换成存根。原图不动。保留方 sidecar 的其他内容不变（`extractor`、`exif`、`sources`、不认识的顶层键）；被并入方的 `exif` 不带过来，存根里放不下，这和导入时配成的一对只记图片的事实是一样的。
- **人做过的决定哪边算数，由日志的先后决定**，不是挑的：合并后重建把每条记录经别名应用到保留方，两边都改过的字段后改的生效，一边加、另一边后来删掉的标签就没有了，合并之后再点名被并入方的操作落在保留方上。
- **索引是重建出来的，不是补出来的**。`put_sidecar` 遇到存根只写一行别名，不会去掉被并入方原来的行；而且两边的日志结果要按先后合起来，索引的行不记先后，从行算不出来。所以合并写完两个 sidecar 之后调一次 `rebuild_index`。`put_sidecar` 和 `apply_record` 都没有动。代价是每次合并一次整库重建（10 万资产加 10 万记录约 17 秒）；配对修复把一个库的所有合并放在一个标记、一次重建里。
- **崩溃**：动第一个 sidecar 之前写 `meta/<slug>/.merging`，内容是 `{"v":1,"pairs":[{"kept","kept_key","absorbed","absorbed_key"}]}`，索引重建完才删。先写保留方、再写存根，所以被并入方的 blob 任何时刻都至少有一个 sidecar 列着。写入方启动时发现标记，就只凭 sidecar 把每一对做完（被并入方的键上还是资产：保留方没有那个内容哈希就补上，再写存根；已经是对的存根：这一对完了），然后重建索引、删标记；做完是幂等的，恢复途中再死一次还是同一种情况。`.importing` 做不了这件事：它只会"把 sidecar 重读一遍"，而半截的合并里两个 sidecar 都列着同一个视频，重读不会把它做完。标记读不出来、是更新的版本、或者它点名的 sidecar 不是这次合并任何时刻会留下的样子：写入方以"数据损坏"停下，标记留着，等人看。`verify` 报 `interrupted-merge` 警告（有没有索引都报），只读的 `Viewer::open` 在标记还在时拒绝打开。四个失败点：`merge.marked`、`merge.kept_written`、`merge.stub_written`、`merge.rebuilt`。
- 不认识 `.merging` 的旧程序打开这样的目录，会把两个 sidecar 都读进去、报重复内容，合并要等新程序来做完。

### 23.2 内容标识符与配对

- **抽取器 3**（`EXTRACTOR_VERSION` 3）读 Apple 的内容标识符，记在 `exif.content_identifier`（用户 2026-11-27 定：它是文件里的事实，归 sidecar）。图片：EXIF 的 MakerNote（标签 `0x927C`）以 `Apple iOS\0\0\x01MM` 开头，后面是一个大端的 IFD，偏移从 MakerNote 的第一个字节算起，标识符是其中的标签 `0x0011`（ASCII）。视频：QuickTime 的 `mdta` 键 `com.apple.quicktime.content.identifier`。只有形状是 UUID 的值才记（36 个字符，十六进制加四个连字符），读错的 MakerNote 因此配不出对；按文件里写的原样存，比较时不分大小写。
- **`reextract` 到版本 3 只许 `content_identifier` 从无到有**；从版本 1 来的同时适用版本 2 的宽高规则，已经是版本 2 的宽高不许再变。别的字段会变的照旧留下并列出（21.2）。报告里多一个 `identifier_filled`。
- **索引**：`asset.content_identifier` 一列加一个按 `upper()` 的索引，`SCHEMA_VERSION` 2（旧索引在下次启动时整库重建，没有迁移）。
- **`fotela repair --pair-live-photos [--library <slug>] [--apply]`**：在不在回收站里的资产中按标识符分组。一组恰好是"一张没有视频的单文件图片"加"一个单文件视频"才合并；其余的（三个以上、两张图、两段视频、图片已经有视频、有一方不止一个文件）逐组列出、不动。文件名不参与。不加 `--apply` 只报告。一个库的所有合并走一次 `Instance::merge`。

### 23.3 放视频那一半

- `GET /o/<asset_id>?role=live_video` 给出那个角色的文件，规则与主文件完全一样（字节范围、`ETag` 是它自己的内容哈希、它自己的类型和导入时的文件名、`private, no-cache`、不占解码名额）。不带 `role` 或 `role=primary` 是主文件；资产没有这个角色的文件是 404（`no-store`）。
- `/o/` 和 `/t/` 的查找跟着别名走：点名被并入方的地址，答的是保留方。
- `/api/timeline` 的条目在有视频那一半时带 `"live_video": true`（没有时不带这个键）。网页的格子上多一个"LIVE"角标；打开这样的图片，下方有一个"Play live photo"按钮，按了才去取视频、在原处播放，放完或放不了都回到图片，放不了时按钮消失。内容安全策略没有变。

### 23.4 验证

- 测试从 305 个到 368 个，全部通过；`cargo fmt --check`、`clippy -D warnings`、`cargo deny`、`openspec validate merge-assets --strict` 通过。`equivalence` 的长跑（301 个种子，各 250 步）通过，约 16 分钟，其中做了 2524 次合并，在线索引与重建索引一致。
- 合并（`fotela-core/tests/merge.rs`，11 个；每个主要场景都按"图片的 sidecar 排在视频前面"和"排在后面"各跑一遍，重建就是按这个顺序读的）：两个 sidecar 的内容逐项核对、存根逐字节核对，别的文件一个字节都没变；被并入方的标签、收藏、相册、标题到了保留方；两边都改过的后改的生效；合并后点名被并入方的操作落在保留方，丢了索引再开也一样；清除保留方连同两个原图和存根一起删掉；11 种拒绝什么都不改；手工摆出四个中断状态（各带"索引也丢了"一遍），只读的 `verify` 先报警告，下一个写者做完，结果与真合并逐字节相同；用不了的标记让写者停下且原样留着。
- `equivalence`：导入里多了没有同名图片的短视频，步骤里多了合并；合并自己会重建索引，所以每次合并**之前**先拿在线索引和现重建的比一次，否则合并前攒下的差异会被它盖掉。被并入方的 id 留在随机操作的候选里。短跑的 24 个种子做了 63 次合并（少于 10 次测试就失败）。
- 崩溃（对真实可执行文件）：四个失败点各杀一次，各再带"同时删掉索引"一遍：`verify` 报 `interrupted-merge`，只有 `merge.kept_written` 另有一条 `duplicate-content` 错误；`fotela repair` 说"a merge was interrupted; finished 1"，之后 `verify --full` 干净、少一个资产、存根在原来的键上、原图清单不变、转储与重建后相同；`serve` 在这样的目录上启动也会做完并在启动的几行里说出来，被并入方的地址当场就答保留方的图片。另有一个测试核对 `failpoint::ALL` 里 `merge.` 开头的名字与测试用的四个完全一致。
- 内容标识符：MakerNote 的布局先照公开的描述写，合成样本也是照同一份描述造的，所以单靠测试发现不了布局写错；2026-11-27 在验收库的原图上就地核对了数字（没有拷出、没有看内容）：648 张图片里 83 张的 MakerNote 以那个头开始，其中 1 张 HEIC 有标签 `0x0011`（类型 2，长度 37，偏移从 MakerNote 起算处是一个 UUID），同一个 UUID 恰好在 1 个 MOV 的 `mdta` 键里。解析器另有截断到每一个长度、错头、小端、偏移越界、类型不对的单元测试。
- 验收库（在它目录里的一个 APFS 克隆 `ma-clone` 上跑，验收库本身没动；只核对数字）：旧索引（schema 1）在第一次打开时整库重建并说了出来；`reextract` 演练与 `--apply` 一致，918 个全部重写到版本 3，2 个补上标识符（1 张 HEIC、1 个 MOV），0 个留下、0 个读不了；`repair --pair-live-photos` 演练报 1 对、0 组留下，`--apply` 合并 1 对；之后 917 个资产、918 个 blob，日志仍是 0 条，`verify --full` 918 个原图 0 错 0 警告，原图清单（路径、大小、修改时间）的摘要前后相同，在线索引的转储与重建后相同，再跑一次找不到可配的。验收库里只有这一张按标识符认得出的 Live Photo，所以"留下不动的组"在真实文件上一次都没触发过。克隆还留在验收目录里（安全钩子不让代理删仓库以外的目录），要用户自己删。
- 网页（无头 Chrome，`target/ma/web` 里的合成库：真的 JPEG 和真的 H.264 视频各一，用 `fotela merge` 合并；另一对的视频是浏览器放不了的 H.263）：格子上有"LIVE"角标；打开图片，按钮在，按之前没有任何对 `?role=live_video` 的请求；按下后视频在原处播放（`currentTime` 在走），放完图片和按钮都回来；普通图片没有按钮；放不了的那一对按下后图片留着、按钮消失；被并入方的 `/o/` 和 `/t/` 都答保留方（`ETag` 相同）；控制台没有任何报错。Safari 没试过，也没有人用手点过。
- CI 没有跑（没有推送）。

### 23.5 没做的

- 网页里合并；撤销合并；连拍和 RAW+JPEG 的成组（另一种关系）；安卓的 Motion Photo（视频藏在一个文件里）。
- 视频那一半没有自己的缩略图，也没有悬停或长按播放。图片出不了缩略图时（没有对应的解码器）网页上没有播放按钮。
- 合并在很大的库上要一次整库重建：10 万个资产加 100 万条记录 28.1 秒（8.2），在一分钟的门槛之内，没有为它做检查点。
- 断电下的行为没测过（崩溃测试只模拟杀进程）；Windows 只在 CI 里跑。

## 24. 外部库：原地索引一个现有目录（2026-11-27 实现）

OpenSpec 变更 `external-libraries`，计划 D14 和 3.16。P0 给它留了位置：定位符的 `x:` 形式（4.2）、按 `asset_id` 的 sidecar 键（4.4）、`Capabilities`（4.3）。第 11 节没有改：外部资产的 sidecar 就是 v1 的 sidecar，一个字段都没加；`library.json` 多一个可选的 `external_root`（`v` 仍是 1，没有它的文件写出来与以前逐字节相同，有逐字节的测试钉着）。

### 24.1 什么是外部库

- **`fotela library create <slug> --external <目录>`**：原图留在用户自己的目录里，fotela 只在自己的 `meta/<slug>/` 下记 sidecar 和日志，`originals/<slug>/` 根本不建。目录必须存在，规范化成绝对路径后记进 `external_root`；它与数据目录不能互相包含，与别的外部库的目录也不能互相包含。一个库一个根目录。
- **那个目录永远不写**：不建、不改、不改名、不删，包括不往图片旁边放任何文件。`ExternalStore`（`fotela-store/src/external.rs`）只用只读方式打开文件，凡是写的方法一律拒绝（`Unsupported`）；每一层的测试都把目录前后的名字、大小、修改时间和内容比一遍（含点文件）。
- **真相是那个目录加 `meta/<slug>/`**，fotela 只拥有后者。索引照样是缓存：`rebuild` 只读 `meta/`，目录不在（盘没挂）也能重建。
- **一个数据目录一个 `Stores`**（`fotela-store/src/stores.rs`）：blob 的每个方法本来就带着库，按库分给 `PlainStore` 或那个库的 `ExternalStore`；sidecar、日志、文档、缩略图永远在 `PlainStore`。`Instance` 和 `Viewer` 拿的是 `Stores`，上层照旧只见定位符。**上层只通过 `capabilities(lib)` 知道一个库不能写、不能删**；例外只有 `scan`（它就是外部库的导入器）和 `verify`（要分清"目录够不着"和"文件没了"）。
- 定位符 `x:1:<相对路径>`，相对路径照文件系统给的原样（见 4.2）。名字里的 `:` 和 `\` 在允许它们的文件系统上照常能用（明文库的 `safe_join` 不许，外部库自己拼路径）；空的、以 `.` 开头的、带 NUL 的路径段一律拒绝，Windows 上再加 `:` 和 `\`。点文件和点目录不看，符号链接不跟，名字不是 UTF-8 的文件报出来、不收。
- `import` 和 `repair --adopt-orphans` 拒绝外部库（不点名库的 `--adopt-orphans` 跳过它）：没扫到的文件不是孤儿。`merge`、`repair --pair-live-photos`、`reextract`、`takeout`、`time-zone` 只写 `meta/`，在外部库里照常能用。

### 24.2 `fotela scan --library <slug> [--full] [--accept-empty]`

扫描是外部库的导入器，没有 `--apply`（它像 `import`，不像那几个默认演练的命令）。**身份是内容**：内容哈希与导入的资产同一种算法。

- **新内容**：库里没有的内容成为一个新资产，一个文件一个资产（扫描不配 Live Photo，之后可以 `merge`）。每个文件各自提交：写 sidecar（提交点，键是 `by-id/<asset_id>.json`，`sources` 记 `scan`，`original_name` 是文件名），再在一个索引事务里入库并记下"读过它"。所以第一次扫描被打断，再跑一次接着来，已建的资产不变。
- **读过的不再读**：索引里的 `external_seen (library_id, locator, size, modified_ns, content_hash)` 记着每个文件上次整个读的时候的大小、修改时间和哈希，三样没变就不再读。它是缓存里的缓存：不来自 sidecar 或日志，不在规范转储里，重建之后是空的（下一次扫描把每个文件读一遍）。`--full` 不信它，全部重读；大小和时间都没变而内容变了的文件，靠 `scan --full` 和 `verify --full` 发现。同样看不出来的还有：大小相同、修改时间也相同的两个文件互换了名字（改名不改时间；Linux 上几毫秒内写出的文件时间相同，CI 上就是这样撞出来的），也要 `--full`。记住的文件如果库里没有它的内容（文本文件、还不支持的 RAW），每次只重新认一下类型，不重新算哈希。`SCHEMA_VERSION` 3。
- **走完整个目录之后**，对库里知道的每个文件：

  | 这次走到的 | 结果 |
  |---|---|
  | 它的内容还在记着的位置 | 不动 |
  | 它的内容只在别的位置 | **移动了**：把 sidecar 里这个 blob 的 `locator` 和 `original_name` 改成第一个找到的位置，别的一个字节不动 |
  | 它的内容哪里都没有 | 这个资产打上标签 `original missing`（只打一次） |

  所以原地改过的文件是一个新资产，原来那个资产被打上标签、元数据全留着；已知文件的第二份拷贝只算重复，原件删了以后拷贝顶上。**扫描可以重写已有的 sidecar**（用户 2026-11-27 定，这是 `reextract`、`merge` 之后第三处），只改这两个字段，绝不动 `asset_id`、哈希、大小、类型和 `exif`。
- **标签按资产算**：合并过的资产有两个文件，任何一个的内容找不到就打标签，全都找到才摘掉，同一次扫描里不会又打又摘。打和摘都走已有的 `tag.add` / `tag.remove`，执行者是 `scan`，没有新的日志操作；`rebuild` 不读那个目录也能从日志还原它。人手摘掉的，下次扫描会再打上。
- **够不着就停**：根目录不是能列出来的目录，或者里面一个文件都没有而库里有资产，扫描以"library offline"失败（退出码 2），什么都不改：没挂上的盘看起来就是个空目录。目录真的清空了，用 `--accept-empty`。
- **读不了不等于没了**：走目录时有任何目录或文件读不了，这一次就不给任何资产打"缺失"标签，报告里 `missing_not_checked` 为真；移动和"找回来了"照常处理（那是看见了的证据）。
- **清除过的内容不回来**：文件还在目录里，但它的哈希在 `purged` 里，扫描跳过并列出。
- **崩溃**：与导入、`reextract` 同一个 `.importing` 标记，写第一个 sidecar 之前放下，全部入库之后删；什么都没变的扫描不放标记，`meta/` 下不多一个字节。失败点 `scan.sidecar_one`、`scan.sidecars`。标签走日志，写到一半的由启动时重放补上，下次扫描再按索引重新算一遍。
- 报告：`scanned`、`hashed`（这次整个读过的）、`assets`、`bytes`、`duplicates`、`moved`、`missing`、`found`、`missing_not_checked`、`skipped`、`failed`；报告里的位置是定位符。有读不了的文件退出码是 1。

### 24.3 删除、原图和缩略图、`verify`

- **删除只是隐藏**：回收站本来就只走日志。清除（`asset.purge`）照常删 sidecar、把内容哈希记进 `purged`，但在不可删的库里跳过删 blob 那一步，在线和启动时补做都是同一个函数（`delete_asset_files` 先问 `capabilities(lib).deletable`）。操作的语义和记录没有变。
- **带 `original missing` 标签的资产不给原图，也不再新做缩略图**：原地改过之后，旧资产记着的路径上已经是另一张图，按旧的内容哈希把它给出去是错的。已经缓存的缩略图照常显示（缓存按旧内容哈希存，是对的那张）。这条对所有库都成立，查的是合并别名解析之后的那个资产；合并过的资产丢了任何一半，两半都不给。
- **目录不在时**（盘没挂），不可写的库里打不开的原图算"没有"（404），不是错误；时间线和已缓存的缩略图照常。
- **两次扫描之间**索引记的还是上一次扫描的结果。给原图或新做缩略图之前，不可写的库先看一眼那个位置上的文件：不在了，或者大小与 sidecar 里的不一样，就算"没有"，不拿它当旧资产给出去，也不把它的缩略图缓存到旧内容哈希名下。大小没变而内容变了的看不出来，要等扫描。
- **`verify`**：外部库没有"孤儿"这一遍（没扫到的文件不是孤儿）；列着的文件不见了是 `external-missing`，大小或（算哈希时）内容不对是 `external-changed`，都是错误，提示去跑 `scan`；根目录够不着只报一条 `library-offline` 警告，不逐个文件报。`verify` 照旧什么都不写。

### 24.4 验证

- 测试从 368 个到 465 个，全部通过（本机，带随包的 HEIC、视频解码器和 `fotela-raw`）；`cargo fmt --check`、`clippy -D warnings`、`cargo deny`、`openspec validate external-libraries --strict` 通过。`equivalence` 的长跑（301 个种子）通过，约 17 分钟（它不含扫描：扫描对索引只做 `put_sidecar` 和标签操作，各自的"在线等于重建"由下面的测试核对）。
- 存储层（`fotela-store/tests/external.rs`、`stores.rs`）：只读那一半的一致性测试（`conformance::read_only`）；把每个方法都调一遍（被拒绝的也调），目录的名字、大小、时间、内容前后相同；点文件、点目录、符号链接不列；定位符出不了目录；名字里带 `:` 和 `\` 的文件列得出也打得开；目录不在时"离线"且每个文件都是"没有"。
- 扫描（`fotela-core/tests/scan.rs` 12 个、`rescan.rs` 18 个）：每个文件一个资产、键是 `by-id/`；再扫一次什么都不读、sidecar 和转储逐字节不变；`--full` 全读；改了时间的文件只重读它；目录不在或被清空时停下且 `meta/` 一个文件不多不少；改名的目录三个资产跟着走、标签和收藏还在、重写的 sidecar 把旧位置和旧名字按文本换回去后与原文件逐字节相同；原地改过的是新资产、旧的打标签；删了的只打一次标签（日志不再长）；放回来（原处或别处）摘标签、还是那个资产；拷贝顶上；两个文件互换名字；合并过的两文件资产任何一半丢了打一次标签、两半一起移动只重写一个 sidecar；读不了的目录或文件不导致任何标签（以 root 运行时这两个测试打印 `NOT TESTED`）；人手摘掉的标签下次扫描补上；每种情况之后重建的索引与在线的转储相同。
- 清除与重建（`external_purge.rs` 6 个）：清除删 sidecar、文件留着、内容进 `purged`、再扫不回来；"记录进了日志、索引没跟上、sidecar 还在"的中断状态在下次启动时做完且文件不动；目录改名挪走之后重建、连索引一起删了再开，转储都与之前相同，缓存过的缩略图照常、没做过的是"没有"。
- 看（`external_view.rs` 9 个）、`verify`（`external_verify.rs` 8 个，每次 `verify` 前后数据目录和那个目录逐字节相同）、命令行（`crates/fotela/tests/external.rs` 8 个，退出码 0 / 2）。
- 崩溃（对真实可执行文件，`crash.rs` 多 4 个）：`scan.sidecar_one` 第 1、2、5 次和 `scan.sidecars` 各杀一次，`verify` 报 `interrupted-import`（最多再加一条 `index-mismatch`），再扫一次每个文件一个资产、已建的资产 id 和位置不变、**第二次读的文件数恰好是 13 减去第一次做完的**；杀了之后把目录挪走，`repair` 照样修好，`verify` 只有一条 `library-offline`；记移动和记丢失的途中在 `scan.sidecar_one`、`op.validated`、`op.appended`、`scan.sidecars` 各杀一次，之后移动记下了、标签恰好一条。
- **真实目录**（2026-11-27，验收样本 `src1/`，8.1 GB、1431 个文件；数据目录放在仓库的 `target/el/acc/` 下，只核对数字，没有看内容）：第一次扫描 9.5 秒，918 个资产、40 个重复、473 个"不是照片或视频"（Takeout 的 JSON）、0 个读不了；**918 个内容哈希与验收库导入得到的 918 个完全相同**（两边各不多一个）；再扫一次 0.03 秒、读 0 个文件；`verify --full` 918 个原图 0 错 0 警告；重建前后的转储相同；`--full` 再读一遍结果不变。扫描、再扫、`verify --full`、重建、`--full` 之后，那个目录的清单（每一项的名字、大小、修改时间、类型，1485 行）和每个文件的 SHA-256（1431 个）与之前逐字节相同。这就是计划 P1 的判据"索引前后该目录逐字节不变"。
- CI（PR #16）：macOS、Linux、Windows 和 `cargo deny` 都通过，这是 Windows 和 Linux 第一次跑这些代码。头两次在 Linux 上红了"两个文件互换名字"的测试，原因和处理见 24.2 的"读过的不再读"。
- 没有验证的：真的 Windows 和 Linux 机器上没有人用过；文件名带非 ASCII 字符的真实目录在两个系统之间换着扫；网页上看外部库（HTTP 这一层没有专门的测试，走的是同一个 `Viewer`）；移动、丢失、原地修改只在合成文件上试过，真实目录上只做了第一次扫描和原样重扫；十万个文件。

### 24.5 没做的

- 加密模式下的外部库（D14：不支持）；监视外部目录（扫描靠手动或定时器）；一个库多个根目录；扫描时配 Live Photo；网页里建外部库和触发扫描。
- 两次扫描之间目录里的变动只查大小：原地改过而大小恰好没变的文件，在下次扫描之前会按旧资产给出（内容是新的，内容哈希是旧的），这时第一次做的缩略图也会缓存在旧内容哈希名下、之后一直显示。已经缓存的旧缩略图在改过之后照常显示。
- 同一个目录在 macOS 和 Linux 上扫，带重音的名字定位符可能不同；内容哈希还是认得出同一个资产，重扫时算一次"移动"。
- 被替换成符号链接的文件：列目录时不收链接，但已经记下的定位符打开时会跟着链接走。
- 很大的目录：走目录是单线程的，整个文件清单在内存里；十万个文件的耗时没有量。

## 25. 各平台的验证（2026-11-28）

OpenSpec 变更 `windows-and-linux-verification`。目的是让平台上的问题由测试发现，而不是由第一个在 Windows 上用它的家人发现。这一节记做了哪些测试、测出了什么、还有什么没验证。

### 25.1 加的测试

都在 `crates/fotela/tests/` 下，驱动真的可执行文件。

| 文件 | 在哪跑 | 测什么 |
|---|---|---|
| `smoke.rs` | 三个平台；CI 另用 release 构建再跑一次 | 第一次使用的全过程：导入、`verify --full`、删掉索引后 `rebuild`、`serve` 的一页时间线和一张缩略图。CI 里别处跑的都是 debug 构建，这是唯一跑到 release 构建的地方 |
| `fixture.rs` | 三个平台 | 把仓库里的数据目录 `fixtures/plain-v1/` 拷到临时目录：`verify --full` 只报 `no-index`，`rebuild` 之后规范转储与 `fixtures/plain-v1.dump` 相同，`serve` 给得出时间线、缩略图和原图，再写一条日志之后仍然校验通过 |
| `case.rs` | 只在 Linux（`#![cfg(target_os = "linux")]`） | 同一个目录里只差大小写的两个名字 |
| `windows.rs` | 一个测试在三个平台，五个只在 Windows（`#[cfg(windows)]`） | 长路径、保留名、结尾带点或空格的名字、被别的程序占着的文件；fotela 自己写出的名字 |

按平台分的测试一律用 `cfg` 在编译时取舍，不在运行时跳过，所以不会有"跳过了却显示通过"。

**仓库里的数据目录**（`fixtures/plain-v1/`）是 2026-11-28 在 macOS 上用 release 构建做出来的一个合成的小库：13 个资产（其中一对 Live Photo）、6 条日志记录分在三个段里，只有真相文件（`instance.json`、`originals/`、`meta/`），连转储一共约 21 KB。`db/` 和 `derived/` 不在里面，所以每个平台也顺带从别的系统写的真相文件重建了一次索引。仓库根的 `.gitattributes` 把这个目录标成 `-text`：sidecar 和日志段是按字节算哈希、成链的，Windows 上检出时换一次行尾就全坏了。**它只做一次，以后不重做**：它的用处就是让别的系统、以后的版本去读这一个系统、这一个版本写下的字节；哪天读不了，错的是改动，不是它。做法记在 `fixture.rs` 里那个默认不跑的 `make_the_fixture` 和 `fixtures/README.md`。

### 25.2 Windows 上测出了什么

在用户的 Windows 11 虚拟机上跑的（build 26100，CI 用的那一台，经 Proxmox 的 guest agent 以 SYSTEM 身份执行，只用 `C:\fotela-dev` 一个目录）。本机编译不了 Windows 的代码（C 的依赖要微软的汇编器），所以这些测试只在那台机器上编译和运行过。

- **一个 bug，已修**：数据目录的路径超过 260 个字符时，`fotela init` 以 `index database: unable to open database file` 失败。fotela 其余的文件操作都走 Rust 标准库，标准库自己处理长路径；SQLite 是直接调 Windows 的，受 260 的限制。修法在 `fotela-index/src/lib.rs` 的 `for_sqlite`：在 Windows 上把数据库文件所在的目录解析成 `\\?\` 形式再交给 SQLite，别的系统上原样返回。打开和新建数据库的三处都经过它。不涉及磁盘格式，`SCHEMA_VERSION` 没变。修完之后，300 多个字符深的数据目录上 `init`、建库、导入、`verify --full`、`rebuild`、`serve` 全部通过。
- **没有问题的**：导入源的路径超过 300 个字符；名字是 `CON.jpg`、`NUL.jpg`、`aux.png`、不带扩展名的 `NUL`；`a.jpg.` 和 `a.jpg` 并排、`b.jpg `（结尾是空格）和 `b.jpg` 并排。全都按自己的名字、自己的内容导入了。原因是导入一开始就把源目录解析成规范路径（`import.rs`），在 Windows 上得到的是 `\\?\` 形式，其下的每个名字 Windows 都照原样对待，不会去掉结尾的点、也不会把保留名当成设备。这一点现在有测试钉住：哪天不再规范化，`a.jpg.` 就会被当成 `a.jpg` 读进来，测试会失败。
- **被占着的文件**：别的程序以不共享的方式打开着的源文件，导入报 `FAILED <路径>: cannot be opened: ...(os error 32)`，退出码 1，其余文件照常导入；放开之后再导入一次就补上。
- **fotela 自己写的名字**（三个平台都测）：数据目录里没有一个路径段是保留名、以点或空格结尾、含 Windows 不许的字符或超过 255 个 UTF-16 单元；相对路径的长度测试里限在 120 个字符以内，给数据目录自己的路径留了约 140 个字符才到 260。所以在 Linux 或 macOS 上建的库拷到 Windows 上，名字不会出问题。
- 整套测试在那台虚拟机上：55 个测试程序全部通过，461 个测试通过、0 个失败（`FOTELA_TEST_RAW=works`）。
- CI（PR #18，2026-11-28）：macOS、Linux（x86_64）、Windows 和 `cargo deny` 都通过；新加的那一步（release 构建的冒烟测试）在三个平台上各 `1 passed`。

### 25.3 只差大小写的名字（Linux）

导入按"目录 + 小写的主文件名"把源文件分组，为的是给 Live Photo 配对（`IMG_1.heic` 配 `img_1.MOV`）。于是 `A.JPG` 和 `a.jpg` 落在同一组。测下来没有问题：一组只有在恰好是一张图加一段短视频时才合成一个资产，两张图仍然是两个资产，各有各的名字和内容；再导入一次什么都不变。fotela 自己建的路径除日志段名之外全是小写，没有两个只差大小写的，所以在区分大小写的系统上建的库可以拷到不区分的系统上。

一个已知的局限：同一组里有三个文件时（`IMG_1.HEIC`、内容不同的 `img_1.heic`、`IMG_1.MOV`），视频不配给任何一张图，得到三个资产。内容不丢、名字不错，只是少配了一对。

Windows 上没有测只差大小写的两个名字：要管理员逐个目录打开区分大小写才摆得出这种情况。

### 25.4 6.2 的弱保证

Windows 上"sidecar 在而原图目录项丢失"说的是断电，这里没有办法制造断电，所以它仍然是一条**写明的局限，不是测过的行为**。它所依赖的两件事在三个平台上早有测试：原图不见了而 sidecar 还在，`verify` 报 `missing-blob`（`fotela-core/tests/verify.rs` 的 `missing_original`，`crates/fotela/tests/cli.rs` 的 `exit_codes`）；再导入同一个文件就补回来，sidecar 一个字节不变（`fotela-core/tests/import.rs` 的 `a_missing_or_damaged_original_is_healed_by_importing_it_again`）。这次没有为它加新测试。

### 25.5 没验证的

- 断电。
- 真的有人在 Windows 上用：这次是在虚拟机上跑测试，不是谁拿它管照片。那台虚拟机注册表里 `LongPathsEnabled` 是 1；fotela 的可执行文件没有声明支持长路径的清单，这个开关按理对它不起作用（修之前确实失败了），但没有在关掉它的机器上试过。
- Windows 上：数据目录在网络共享上（`\\server\share`）；`--data` 给的是超过 260 个字符的相对路径；数据目录很深时的解码辅助程序（`fotela-raw`、HEIC 和视频的解码器，后两个在 Windows 上本来就没有包）。
- **Unraid 的文件系统**：计划里的那一次 Unraid 上的运行，用户 2026-11-28 决定不做。在容器里跑就是 CI 已经在跑的那个 Linux；真正不一样的只是挂进来的共享目录底下的文件系统（Unraid 合并出来的那层 FUSE），文件锁、改名、SQLite 的 WAL 在它上面是否正常没有试过。要把库放到那上面之前先试。
- Linux 本机只有 arm64 的容器；x86_64 只在 CI 里。

## 26. 监视目录（2026-11-28）

OpenSpec 变更 `watch-folder-import`，计划 D15。手机上的照片由现成的同步工具（Syncthing、PhotoSync 之类）放进一个目录，fotela 把出现在那里的文件自己导入，不用谁去敲命令。代码在 `fotela-core/src/watch/`。

### 26.1 配置

- `fotela watch add <目录> --library <slug> [--delete-after-import]`、`fotela watch list`、`fotela watch remove <目录>`。配置是数据目录里的一个实例文档 `watch.json`（`{"v":1,"folders":[{"dir","library_id","delete_after_import"}]}`），经 `MetaStore::put_doc` 写。它是**真相**，不是缓存：恢复出来的数据目录盯的还是那些目录。按库的 id 记，不按 slug。它是新文档，第 11 节定死的格式一个没动；经监视目录导入的 sidecar，`sources[].kind` 仍是 `"dir"`。
- **只在服务端停着的时候改配置**。这三条命令和别的命令一样要拿锁，`serve` 运行时会报"in use"；`serve` 启动时读一次配置。运行中改配置没做。
- `watch add` 拒绝：不存在的目录；与数据目录互相包含的；与某个外部库的目录、或另一个监视目录相同或互相包含的；目标是外部库的。

### 26.2 什么时候算"写完了"

- **看两次，不看文件的年龄**（`settle.rs`）。隔开至少一个静置期（`watch_settle_ms`，默认 10 秒）的两次查看里，大小和修改时间都一样，才算稳定。同步工具会保留手机上的修改时间，所以"修改时间早于 N 秒前"会把拷到一半的文件当成写完了。判定是一个纯函数，时间作为参数传进去（运行时用单调时钟，改系统时间不影响），所以它的测试不睡眠。
- **按组稳定**。同一目录里主文件名相同（不分大小写）的文件是一组，和 `import` 的分组一样；一组里还没处理过的文件全部稳定了，才整组交给导入。所以前后脚到的 `IMG_1.HEIC` 和 `IMG_1.MOV` 配成一个资产。视频在图片已经导入之后才到的，自成一个资产，用 `fotela repair --pair-live-photos` 合。
- **不看的名字**：任何一层以 `.` 开头的（`import` 本来就这样，Syncthing 的 `.syncthing.*.tmp` 在内），以 `~` 开头的，以 `.tmp`、`.part`、`.partial`、`.crdownload` 结尾的（不分大小写）。这些文件不导入，也不出现在任何列表里。符号链接不跟。用哪个同步工具用户还没定，所以没有按目录配置的忽略清单。
- **已知的局限**：没用临时名字、中途停顿超过静置期的拷贝，会被当成写完了导入半个文件；完整的文件之后成为第二个资产。前一个可以像别的资产一样进回收站、清除。

### 26.3 扫描是准的，通知只是提醒

- `notify` 8.2 盯着每个监视目录（递归），它的事件只用来把下一次扫描提前；至少每 `watch_scan_every_ms`（默认 60 秒）完整列一遍目录。**没有任何文件是只凭一个事件导入的**。读文件产生的事件（`Access`）不算，不然 watcher 会被自己叫醒。
- 某个目录装不上通知（网络盘、到了系统上限）时，状态里 `notifications` 为 `false`，靠定时扫描照常工作。目录不见了再回来，会重新装一次。
- **依赖和许可**（用户 2026-11-28 定）：`notify` 自己是 CC0-1.0；它在 Linux 上带来的 `inotify`、`inotify-sys` 是 ISC，不在允许清单上，`deny.toml` 里只给这两个包开了例外。`notify` 9 没用：它还要 BSL-1.0（`xxhash-rust`）和 Rust 1.91；`Cargo.toml` 里钉在 `>=8.2, <9`。

### 26.4 谁来写

- **watcher 在写入进程里**。单独的进程拿不到 `serve` 占着的排他锁。"`serve` 只写两样东西"这条规则由用户 2026-11-28 扩成三样：日志、缩略图，以及从配置好的监视目录导入（原图、sidecar、索引的行），走的是同一条导入管线和同一个写入顺序。（同一天又添了第四样，账号文档，见第 27 节。）`fotela watch run [--once]` 是不带 HTTP 的同一段代码。
- **两个线程分工**（`run.rs`）。`fotela-watch` 线程列目录、判稳定、拿着 `notify`，这些都不碰 `Instance`；导入一批、写 `watch_seen`、删源文件经 `Writer::run` 在写入线程上做，一次最多约 `watch_batch_files`（默认 64）个文件（一组不拆开），所以网页上的操作只排在一小批后面。每批之后更新一次状态。
- **目录的毛病从不变成错误**。`Writer::run` 里除 `Rejected` 以外的错误会让写入线程永久停下，所以读不了的文件、不见了的目录都以报告的形式返回 `Ok`；只有数据目录自己出问题才是 `Err`。目录不可达时状态为 `reachable: false`，什么都不导入，`watch_seen` 一行不忘，下次再试。
- **导入的入口**是 `Instance::import_units(lib, units)`：只导入给定的文件，并逐个说明结果（新资产、库里已有、跳过及原因、失败及原因）和内容哈希。**清除过的内容不会自己回来**：这个入口跳过内容哈希在"已清除集合"里的文件（`skipped`，"this content was purged"），和 `scan`、`repair --adopt-orphans` 一样；文件默认留在监视目录里，重建之后 `watch_seen` 又是空的，不拦的话清除掉的照片会自己回来。`fotela import` 是人明确要求的，仍然可以把清除过的内容重新导入（6.5）。这一条是实现时加的，事先没有问过用户。批的代码还是 `import` 那一份，`.importing` 标记、写入顺序、故障点都没变。

### 26.5 记住处理过的文件

索引里的 `watch_seen` 表（`SCHEMA_VERSION` 3 → 4），键是（监视目录，相对路径），记大小、修改时间、结果（`imported`、`duplicate`、`skipped`、`failed`）、原因、内容哈希。大小和时间与记录一致的文件不再读。文件没了，对应的行就忘掉。`failed` 的行在文件变了之后重试，每次 watcher 启动时也重试一次。它和 `external_seen` 一样是缓存：不进规范转储，重建之后是空的，那时每个文件再读一遍、发现库里已有。

升级的代价：`SCHEMA_VERSION` 变了，现有的索引第一次打开时重建（10 万资产约 17 秒，8.2），`external_seen` 也随之清空，外部库的下一次 `scan` 会把每个文件再哈希一遍。

### 26.6 导入后删除

`--delete-after-import` 是每个目录一个开关，默认不删。它是 fotela 里**唯一**删数据目录之外的文件的代码（`remove.rs`），所以每一步都重新证明，不信刚才发生过什么。一批的索引事务提交之后，对每个"新资产"或"库里已有"的文件依次：

1. 索引里这个库有一个哈希相同的 blob；没有就留下（`failed`）。
2. 把库里那份原图整个读回来算哈希，要等于导入时的哈希；不等就留下（`failed`："the stored original does not match"）。
3. 源文件的路径每一段都是普通名字、途经的每一层都是真目录（不是符号链接），它自己是普通文件，大小和修改时间还是列目录时的样子，并且再读一遍内容、哈希仍然相同；任何一条不满足就不动它：文件变了或不见了的，留给下一次查看；大小和修改时间没变而内容变了的，记 `failed`（"the file is not the one that was imported; it stays"），不再每次读。
4. 这时才删。删不掉的留下并记原因和哈希，不再重复拷贝。

跳过和失败的文件从不删；目录从不删。提交之后、删除之前被杀掉，文件还在；下次扫描把它再读一遍、发现库里已有，在同样的检查下删掉。故障点 `watch.before_delete` 在索引事务和第一次删除之间。

**同步工具与删除**：双向同步的工具会把这次删除传回手机。命令的帮助里写了这一点。

### 26.7 看得见

`fotela watch list [--json]`（服务端停着时）和 `GET /api/watch`（服务端运行时，只读，在同一道本机检查之内）给出每个目录：库、开关、此刻可不可达、按结果的计数、跳过和失败的文件及原因。运行中的 watcher 另给还没稳定的文件数、通知是否可用、上一次扫描的时间。`fotela watch run --once` 扫到没有文件在等为止就退出：0；有失败的文件、有目录不可达或有毛病（比如库没了）时为 1；没有配置任何监视目录时为 2。

### 26.8 验证

规格里的情形和钉住它的测试：

| 情形 | 测试 |
|---|---|
| 一千个文件；中途被杀 | `fotela/tests/watch_bulk.rs`：`a_thousand_files_are_all_imported_once_although_the_watcher_is_killed_in_the_middle`（与一次 `fotela import` 的原图清单逐项相同；杀的时候 400 个里导入了约 100 个） |
| 图片和它的视频 | `settle.rs`：`a_picture_and_its_video_are_ready_together_or_not_at_all`；`fotela-core/tests/watch_run.rs`：`a_picture_and_its_video_dropped_together_become_one_asset` |
| 服务端照常写 | `fotela/tests/watch_serve.rs`：`an_operation_is_recorded_while_a_large_drop_is_being_imported`（打印当时导入到第几个；本机三次是 600 个里的第 8、1、8 个） |
| 慢慢拷进来的文件；修改时间很旧 | `settle.rs`：`a_file_that_grew_between_looks_starts_waiting_again`、`a_file_with_last_years_modification_time_still_needs_two_looks`；`watch_run.rs`：`a_file_still_growing_is_not_imported_until_it_stops` |
| 临时名字 | `settle.rs`：`temporary_and_hidden_names_are_ignored` |
| 重启再扫；重建之后 | `watch_run.rs`：`nothing_is_imported_twice_across_a_restart`；`watch_bulk.rs`：`after_a_rebuild_a_rescan_adds_nothing` |
| 默认不动目录 | `fotela-core/tests/watch_apply.rs`：`the_folder_is_as_it_was_without_the_switch`；`watch_bulk.rs`：`the_watched_folder_is_as_it_was_after_a_thousand_imports`；`watch_serve.rs`：`the_folder_is_as_it_was_after_its_files_are_imported` |
| 带开关的各种情形 | `fotela-core/tests/watch_remove.rs`（15 个，每个"留下"的理由一个）；`watch_apply.rs` 的 `with_the_switch_*`；`watch_bulk.rs`：`with_the_switch_a_thousand_files_leave_an_empty_folder_and_a_full_library` |
| 提交和删除之间被杀 | `watch_bulk.rs`：`killed_between_commit_and_removal_the_file_is_removed_after_a_restart_and_there_is_one_asset` |
| 停着的时候加的文件 | `watch_run.rs`：`files_already_in_the_folder_are_imported_after_start`、`scanning_once_imports_everything_and_returns` |
| 目录不见了又回来 | `watch_run.rs`：`a_folder_that_disappears_is_reported_offline_and_the_writer_keeps_working`；`watch_serve.rs`：`a_folder_that_disappears_is_reported_offline_and_writes_go_on` |
| 配置和各种拒绝 | `fotela-core/tests/watch_config.rs`（15 个）；`fotela/tests/watch_cli.rs`（10 个） |
| 看得见 | `watch_cli.rs`：`watch_list_shows_a_skipped_file_with_its_reason`；`watch_serve.rs`：`the_status_route_reports_each_folder`、`a_skipped_file_is_listed_with_its_reason_and_left_in_place` |

没有一个测试依赖通知真的到达：测试里把扫描间隔调小，靠定时扫描通过；把 `notify` 的回调换成空的，`watch_run.rs` 照样全过（2026-11-28 试过）。清除过的内容：`watch_apply.rs` 的 `a_purged_photo_still_in_the_folder_does_not_come_back`。整套测试 576 个通过（2026-11-28，macOS）；`equivalence` 的长跑通过（1000 秒，`SCHEMA_VERSION` 4）。

**默认参数跑过一次**（release 构建，不设 `FOTELA_DEBUG_TUNING`，落盘开着，2026-11-28，本机）：1000 个各约 1 MB 的合成文件（共 957 MB）`fotela watch run --once` 用了 23 秒，其中 10 秒是静置期；再跑一次不到 1 秒、什么都不读；`verify --full` 0 个错误。

### 26.9 没做的、没验证的

- **真的同步工具一次都没接过**。全部测试用的是合成文件和测试自己写文件的节奏。Syncthing、PhotoSync 实际怎么命名临时文件、拷贝会不会长时间停顿，都没看过。
- **Windows 和 Linux 只在 CI 里跑过**（PR #20，2026-11-28，三个平台和 `cargo deny` 都通过），本机只有 macOS。`notify` 在 Linux（inotify）和 Windows 上的后端只在 CI 的测试里执行过，而测试不依赖通知到达，所以那两个后端的通知是否真的管用没有验证。`settle.rs` 里"不是合法 UTF-8 的名字要报出来"的测试只能在 Linux 上跑，在那次 CI 里第一次跑、通过。
- 监视目录在网络盘上；一个目录里有几万个文件时每次列目录要多久（没量）。
- ~~带开关、且源文件是回收站里某个资产的内容时，文件照样会被删。~~ 2026-11-30 起不删，列为跳过（33.5）。
- 没做：网页上的设置和状态页；服务端运行时改配置；新目录先导几张等人看过再继续（用户 2026-11-28 定不做）；按目录的忽略清单；往外部库里监视导入；加密模式下的监视目录（计划 3.8，默认关）。

---

## 27. 账号、登录和按库的授权（2026-11-28）

OpenSpec 变更 `accounts-and-auth`，计划 3.16。`serve` 从此认得"谁"：本地账号、登录会话、管理员和成员两种角色、按库授予的所有者 / 可写 / 只读。**这一轮仍然只听本机**（用户 2026-11-28 定：监听别的地址是下一个变更；那个变更同一天做了，见第 28 节），所以它现在挡住的只是同一台机器上的别人和别的网页；它的用处是让下一个变更只需要加一个监听地址。按 10 到 30 人的大家庭来做（用户定）。

### 27.1 账号文档

- 账号是**真相**，不是缓存：一个文档 `meta/system/accounts.json`，每次改动整个重写，经 `MetaStore::put_doc(DocScope::System, "accounts.json")`。`DocScope::System` 是存储层为 `meta/system/` 新加的范围，核心层照旧不拼数据目录里的路径；`system`、`audit` 本来就不能当库的 slug。
- 不进索引：没有表，`SCHEMA_VERSION` 没动，`equivalence` 不涉及。`serve` 启动时读一次放在内存里，之后每次改动先写盘、再换内存里的那份。删掉 `db/` 或重建索引对账号没有影响。
- 格式（`fotela-protocol/src/accounts.rs`，有逐字节比对的测试）：

```json
{
  "v": 1,
  "accounts": [
    {
      "account_id": "<ULID>",
      "login": "anna",
      "name": "Anna",
      "role": "administrator",
      "password": "$argon2id$v=19$m=19456,t=2,p=1$<盐>$<哈希>",
      "disabled": false,
      "created": "2026-11-28T10:00:00Z",
      "grants": [{ "library_id": "<库的 id>", "level": "owner" }]
    }
  ]
}
```

  字节规则同 sidecar（两格缩进、按结构体的顺序、结尾一个换行、不认识的键留着并写在认识的键之后）。`role` 是 `administrator` 或 `member`，`level` 是 `reader` < `writer` < `owner`。授权按库的 id 记。`v` 不是 1 就拒绝读。**它从这个变更起算作定死的格式**，与第 11 节那几项一样只增不改。
- **读不了的文档绝不当成"没有账号"**。文件在而解析不了时：`serve` 拒绝启动（退出码 1），`verify` 报 `accounts-unreadable`，任何改动账号的函数都返回错误、不去覆盖它。退回"没有账号"等于把所有库交给任何来问的人。
- 规则（`fotela-core/src/accounts.rs`）：登录名 1 到 32 个 `a-z 0-9 . _ -`，存小写，比较时不分大小写，停用的账号也占着名字；显示名 1 到 64 个字符；口令 8 到 256 字节。只要有账号，就至少有一个没停用的管理员：第一个账号必须是管理员，最后一个管理员不能停用也不能降为成员。**账号只停用、不删除**，日志里的 `user:<id>` 才一直对得上人。管理员不需要授权就有每个库（他本来就拿得到盘上的文件；隐私是成员之间的事）；只有管理员能改账号和授权；`owner` 这一轮与 `writer` 没有区别，留给分享和回收站。
- 口令：Argon2id，19 MiB、2 轮、1 线程、16 字节随机盐，存成 PHC 串，校验时按串里写的参数算，所以以后能调参数。串里的参数超过 256 MiB、8 轮或 8 线程的一律不算、直接当不对（手改过或不怀好意的文档不能让一次登录吃掉几个 G 内存）。实测一次哈希：release 构建 17 毫秒，debug 构建 201 毫秒（本机）；测试用 `FOTELA_DEBUG_TUNING` 把代价调到 64 KiB、1 轮，另有测试钉住真正的默认值。

### 27.2 三种状态

| 状态 | 没带会话的请求 | 它的写操作记的 actor |
|---|---|---|
| 一个账号都没有 | 和以前一样，谁都行（网页上多一个"Set up accounts"） | `web` |
| 有账号 | 401 | — |
| 有账号，且以 `serve --no-login` 启动 | 当作管理员 | `web` |

带着有效会话的请求在哪种状态下都是那个账号，写接口记的 actor 是 `user:<account_id>`（5.4 的表里早就有这个形式；`takeout`、`time-zone`、`scan` 这些不带冒号的仍然是命令自己的名字，网页上换时区记的仍是 `time-zone`）。`--no-login` 只管这一次运行，不落盘，启动时打印一行；它也是忘了管理员口令之后的出路。没有账号的数据目录，行为与这个变更之前逐字节相同，原有的测试文件一个没改，`fixtures/plain-v1` 没动。

### 27.3 一道门，照一张表

每条路由连同它需要什么，写在 `serve.rs` 的一张表里（`table()`），路由器就是从这张表生成的，所以不存在表里没有的路由；`fotela debug routes` 把表打印出来。判定只有一个函数（`auth::decide`），只在一处调用（`admit`），排在原有的 `Host` 检查和"只收自己页面的改动"检查之后，所以安全响应头照样落在每一个应答上。

| 需要 | 路由 |
|---|---|
| 什么都不要 | 网页的地址和 `/assets/{file}`（第 32 节；2026-11-30 以前是 `/`、`/app.css`、`/app.js`）、`/favicon.ico`、`GET /api/session`、`POST /api/session`、`POST /api/setup` |
| 一个会话 | `DELETE /api/session`、`POST /api/account/password`、`GET /api/libraries`（只给有授权的库）、`GET /api/time-zones` |
| 对那个库只读 | `GET /api/timeline`、`GET /api/libraries/<slug>/time-zone`、`/t/<asset_id>/<边长>`、`/o/<asset_id>` |
| 对那个库可写 | `POST /api/libraries/<slug>/ops`、`POST /api/libraries/<slug>/time-zone` |
| 管理员 | `GET /api/watch`（它给出主机上的路径）、`GET /api/accounts`、`POST /api/accounts`、`POST /api/accounts/<account_id>` |

- 没有会话：401。成员问一个没有授权的库、或那种库里的资产：**404，与"根本不存在"同一个应答**（状态、正文、响应头都一样），而且在取解码名额、开任何文件之前就答了。授权不够：403。成员碰管理员的路由：403。`asset.purge` 对谁都照旧拒绝。
- `/t/` 和 `/o/` 的地址里没有库：门卫先问 `Viewer::library_of`（只读索引，跟着合并的别名走，和处理函数用的是同一个解析）。`?library=` 用处理函数自己的那个类型来取，所以 `?library=a&library=b` 这种请求门卫和处理函数看到的是同一个结果（都是拒绝，400）。
- 表里没有的方法落到 axum 的 405，没有匹配的路径落到 404，和以前一样。

### 27.4 会话、登录和猜口令

- 会话只在内存里：32 字节随机数（`getrandom`），写成 64 个十六进制字符放进 cookie `fotela_session_<端口>`（`HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000`；没有 `Secure`，因为只在本机说明文 HTTP）。端口进名字，是因为浏览器按主机而不按端口分 cookie。服务端只留令牌的 BLAKE3 哈希。30 天不用、登出、重启、账号被停用、管理员重设了口令，会话都结束；自己改口令时别的会话结束、当前这个留着。每个账号最多 10 个、总共最多 1000 个，挤掉最久没用的。
- 路由：`GET /api/session`（谁在、能不能建第一个管理员、是否 `--no-login`）、`POST /api/session`（登录）、`DELETE /api/session`（登出）、`POST /api/setup`（没有账号时建第一个管理员并登录；有账号后 409）、`POST /api/account/password`（要当前口令）、`GET|POST /api/accounts`、`POST /api/accounts/<id>`（改名、角色、停用、重设口令、整份替换授权）。口令不对、登录名不存在、账号停用，是同一个 401；登录名不存在时拿一个固定的假哈希照样算一次。任何应答和日志里都没有口令、哈希或令牌。
- **哈希和校验只在阻塞线程上做，同时最多两个**，不上写入线程。账号文档的"读、改、写"整个在一个 `Writer::run` 闭包里；规则上的拒绝是 `Ok` 里的值，不是 `Err`（`Err` 会让写入线程永久停下），只有真的写不进去才是 `Err`。**内存里那份文档的替换、会话的结束，也在同一个闭包里做**：放到处理函数里、等写完再做的话，两次改动可能以相反的顺序落到内存里（管理员刚停用的账号又"活"了），客户端中途断开时干脆不做（审查时查出来并改掉的）。登录在建好会话之后再对照一次当前的文档，口令或停用状态在这期间变了就把这个会话撤掉。
- 猜口令：按（对端地址，登录名）记失败次数，最多一万对。第 5 次失败起，下一次要等 `2^(n-5)` 秒，封顶 30 秒；20 次之后这一对被拒 15 分钟；成功一次清零；被拒的尝试不做哈希。表满了先挤掉失败次数最少的，免得有人用一大堆别的名字把已经锁住的那个名字挤出去重新计数。**只听本机时所有地址都是 127.0.0.1，所以现在实际上是按登录名锁的**：本机上的任何人都能让某个名字一直锁着，出路是 `--no-login`。等监听别的地址之后，"按一对"才真正起作用。

### 27.5 命令行和网页

- `fotela account create <登录名> [--name <显示名>] [--admin]`：口令从标准输入的第一行读（没有为"不回显"加依赖；在终端上运行时会说明输入是看得见的），`fotela account list`。和别的命令一样，服务端运行时用不了。其余的都在网页上做。
- （下面说的是当时的网页；2026-11-30 换成了第 32 节的，行为照旧，问的是 `/api/v1/session`，文字由 React 放进页面，不用 `innerHTML`。）打开先问 `GET /api/session`：没有账号时照旧显示时间线，多一个"Set up accounts"；有账号而没登录时只显示登录表单，**只发这一个请求**；任何请求得到 401 就回到登录表单，并把屏幕上和内存里上一个人的东西清掉。登录后右上角是名字、"Change password"、"Log out"；管理员多一个"Accounts"页：每个账号一行，展开后改名字、角色、停用、重设口令、对每个库选"No access / Reader / Writer / Owner"，"Save"只发改了的部分。别人填的文字一律用 `textContent` 放进页面。

### 27.6 验证

- 整套测试 762 个通过（2026-11-28，macOS），其中这个变更新增的：协议 8 个、账号存储 10 + 16 个、会话表 15 个、限速 14 个、门卫的单元测试和进程内测试（`auth.rs`、`serve.rs`）、对着真的可执行文件的 `account_cli.rs` 11 个、`guard.rs` 14 个、`login.rs` 20 个、`admin.rs` 17 个、`accounts.rs` 24 个、`page.rs` 新增 10 个。
- `accounts.rs` 把 `fotela debug routes` 打印的每一条路由，以六种身份（没登录、没有任何授权的成员、只读、可写、只有另一个库的所有者、管理员）各请求一遍，对照表里写的"需要什么"；另有一个测试把 21 条路由各需要什么逐条钉住。故意把三条路由的声明改松（`/o/` 改成只要会话、写接口改成只读即可、`/api/watch` 改成只要会话）再跑，4 个测试失败；也正是这一次发现"表本身"原来没有测试钉着，补上了。
- "没授权"和"不存在"逐项比过状态、正文和响应头（时间线、缩略图、原图、`role=live_video`、时区的两个路由、写接口；合并过的资产用被并入方的 id 也试了）。没授权的人要缩略图之后 `derived/` 里什么都没有，对照组（有授权的人要同一张）则多出一个文件。
- 建账号、登录、输错口令、改口令、重设、登出一整轮之后，在数据目录的每个文件和服务端的全部输出里搜每一个用过的口令和每一个会话令牌，都没有。
- "忘了管理员口令"这条路有测试：`--no-login` 下不带会话重设口令，去掉这个参数重启，旧口令登不上、新口令登得上（`accounts.rs`：`a_lost_administrator_password_is_reset_under_no_login_and_holds_after_a_restart`）。release 构建的冒烟测试（CI 的最后一步）本机通过。新进来的 12 个 crate 加 `getrandom` 的 `rust-version` 最高是 1.87（`ctutils`），在 1.89 之内。
- 网页在无头 Chrome 里走过三遍（第三遍是 `--no-login`：显示"Login is off"，"Accounts"页可用）。前两遍（经 DevTools 协议驱动，合成的数据目录，两个库）：建第一个管理员、登录、输错口令、改口令、会话在背后被清掉后点一下、登出；管理员加一个成员、在页面上给一个库的只读、以那个成员登录只看得到那个库且写不进去。全程没有页面错误。查出并修了一个毛病：登录表单出现时标签栏没有藏起来（`.tabs` 自己的 `display: flex` 盖过了 `hidden`）。
- 各张卡由另一个模型审查，查出并修掉的里面与安全有关的：校验口令时不设上限地相信 PHC 串里的参数；`AccountChange` 的调试输出会带出哈希；会话的"最后使用时间"会被晚到的请求往回拨；账号文档在内存里的替换可能乱序或漏做；登录与改口令并发时能用旧口令开出会话；限速表满时按时间挤，锁住的名字能被挤掉。整个改动另做了一次 `/security-review`（只读代码，没有运行）：没有达到"高"或"中"的发现。它提到一处低于门槛的：`album.create` 查相册 id 是否已存在时不分库（`fotela-index/src/apply.rs` 的 `validate_op`，这个变更之前就是这样），所以对一个库可写的人能试出某个相册 id 在别的库里存在；只漏"存在"这一点，相册 id 是客户端自己定的不透明串，没有改。

### 27.7 没做的、没验证的

- （2026-11-28 已做，见第 28 节；`serve` 自己的 TLS 仍然不做。）**监听本机以外的地址**（`serve --listen`）连同它带来的东西：可配置的 `Host` / `Origin`、cookie 的 `Secure`、TLS、反向代理转来的地址算不算数。是下一个变更，那时 `--no-login` 在非本机地址上必须拒绝。
- OIDC 等外部认证；分享 token；按相册的权限；账号分组；审计日志（`meta/audit/`）；在网页里建库；删除账号；自助注册。
- 带着一个已经失效的 cookie 登出，得到的是 401，cookie 没有被清掉（网页反正会回到登录表单，下次登录会盖掉它）。等着哈希名额的登录请求排队没有上限（2026-11-28 已加上限，见 28.5）。浏览器按 `immutable` 缓存的缩略图，登出之后同一个浏览器里还看得到已经看过的那些。
- 30 天不用就过期只有单元测试，没有对着真的服务端等过。Safari 和 Firefox 没试过，没有人用手点过；三十个账号同时显示时的样子没看过。Windows 和 Linux 上这些代码只在 CI 里跑过（PR #22，2026-11-28，三个平台和 `cargo deny` 都通过）。
- `album.create` 的 id 查重不分库（见 27.6 末尾）；等相册有了界面时再决定要不要按库查，那会碰到已有操作的语义。
- 手改出来的、没有任何启用的管理员的文档：谁都管不了账号，要用 `--no-login` 进去恢复一个管理员。同一个库在一个账号下写了两条授权（只有手改才会出现）时取高的那条。

---

## 28. 监听本机以外的地址，和设备令牌（2026-11-28）

OpenSpec 变更 `listen-and-device-tokens`，计划 3.17。`serve` 从此可以被别的设备连上，手机 App 和 `fotela push` 这类不是浏览器的程序有了自己的凭据。四件事是用户 2026-11-28 定的：三样（监听、令牌、TLS 的走法）放在一个变更里；**`serve` 自己不做 TLS**，交给反向代理；令牌存在账号文档里；设备第一次用**口令**换令牌（比在网页上显示一个码省事，家里每个人本来就会输口令）。没有新依赖，`deny.toml` 没动。

### 28.1 监听和名字

- `fotela serve --listen <地址:端口>`，与 `--port` 二选一。不给 `--listen` 时一切照旧（只绑 `127.0.0.1`）。
- `--origin <scheme://host[:port]>`（可以给多个）：服务端被人用什么名字访问，要一个个说出来。只收 http 和 https，不带路径；默认端口（http 的 80、https 的 443）去掉，和浏览器发的一样。`Host` 检查和"只收自己页面的改动"检查都照这张单子来；`127.0.0.1:<端口>`、`localhost:<端口>`、`[::1]:<端口>` 永远在单子里。解析是手写的（`crates/fotela/src/origin.rs`），没有为它加 `url` 这个库。
- **"别的设备够得着"** 的判定：监听地址不是本机回环，**或者**有一个 `--origin` 的主机名不是回环名。后一半要紧：`--listen 127.0.0.1:8470 --origin https://photos.example`（反向代理和 fotela 在同一台机器上）是家里最常见的摆法，它一样在网上。
- 启动时拒绝（退出码 2，各有一句说明）：监听非回环地址却没有 `--origin`；够得着而一个账号都没有；够得着而带了 `--no-login`；`--origin`、`--trust-proxy` 没有配 `--listen`；`--origin` 写得不对。
- **允许明文 HTTP**（用户定）：反向代理到 fotela 这一段本来就是明文。有非回环的 http 名字时启动打印一行，网页的登录表单在"http 而且不是回环名"时显示一行警告。
- cookie：设置或清除 cookie 的那个请求（登录、建第一个管理员、登出）的 `Origin` 是 https 时加 `Secure`，否则与以前逐字节相同。名字仍是 `fotela_session_<监听端口>`；在代理后面这不是浏览器看到的端口，没有害处（名字只要在同一主机的两个服务之间不同就行）。
- 没有 `--listen` 时，拒绝别的 `Host` 的那句话没变（`this server only answers on localhost`）；有了之后是 `this server is not reached by that name`。

### 28.2 账号文档里的 `devices`

```json
{
  "v": 1,
  "accounts": [ ... ],
  "devices": [
    {
      "device_id": "<ULID>",
      "account_id": "<ULID>",
      "name": "Anna's iPhone",
      "token": "blake3:<64 个十六进制字符>",
      "created": "2026-11-28T10:00:00Z"
    }
  ]
}
```

- `devices` 排在 `accounts` 之后；没有时读成空，**空的时候不写出来**，所以没有设备的文档与这个变更之前逐字节相同，原有的 golden 测试和 `fixtures/plain-v1` 都没动。每一项和账号一样留着不认识的键。`v` 仍是 1。**`devices` 的各项从这个变更起算作定死的格式。**
- 令牌是 `fd1_` 加 64 个小写十六进制字符（`getrandom` 的 32 字节），只在签发它的那一个应答里出现一次。文档里存的是 `blake3:` 加整个令牌串的 BLAKE3 哈希；256 位的随机数不需要慢哈希。`Device` 和 `NewDevice` 的调试输出都把哈希藏起来。
- 规则（`fotela-core/src/accounts.rs`，都是 `Ok` 里的拒绝）：设备名去掉首尾空白后 1 到 64 个字符；一个账号最多 50 个设备，第 51 个**拒绝**，不去挤掉最老的（一台备份用的旧手机被悄悄登出，比报一个错糟）；删设备要给 id，不是命令行来删时还要是这个账号自己的。
- **令牌什么时候失效**：被撤销；账号被停用；账号的口令被设了新的（自己改、管理员重设都算）。后两样在 `account_change` 里与那次改动**同一次重写**，内存里那份也在同一个 `Writer::run` 闭包里换掉，所以令牌随那次写盘一起停。令牌**不会过期**，权限就是它账号的权限（`asset.purge` 照旧谁都不行）。
- 签发时口令在阻塞线程上校验，设备在写入线程上加，中间可能插进一次改口令或停用。所以 `device_add` 带着"刚才校验用的那个哈希"，账号不在、已停用或哈希已经不是那个，就拒绝（`NotVerified`），应答与口令不对相同。会话当年有同一个竞态（27.4）。
- **旧版本的程序**把 `devices` 当成不认识的键原样留着，不认任何令牌；它改口令或停用账号时不会去掉设备，换回新版本后那些令牌又能用。**不支持在带设备的数据目录上跑旧版本。**

### 28.3 两条进门的路，不混

| 请求带着 | 结果 |
|---|---|
| `Authorization: Bearer …` **和**会话 cookie（那个名字的 cookie，有效无效、空的都算） | 400 |
| 两个以上 `Bearer` 头 | 400 |
| 一个 `Bearer`，是某个没停用的账号的设备 | 就是那个账号；不查 `Origin` 和 `X-Fotela-Request` |
| 一个 `Bearer`，别的任何情况 | 401，**每一条路由都是**，连什么都不要的那些、`--no-login` 下、一个账号都没有时也是：`Bearer` 永远不会落回"谁都行" |
| 没有 `Bearer` | 和以前完全一样 |

- 别的方案的 `Authorization`（`Basic …`）不算令牌，当它不存在：自己带口令的反向代理会把 `Authorization: Basic` 转给每一个浏览器请求，网页不能因此坏掉。
- `Bearer` 后面什么都没有也算一个（坏的）令牌。HTTP 解析会去掉行尾的空格，所以 `Authorization: Bearer ` 到门卫手里是六个字节的 `Bearer`；最初的实现要求 `Bearer` 后面跟一个空格，这种请求就被当成"没带令牌"，在 `--no-login` 或没有账号时成了管理员。审查时查出来并改掉的。
- 带令牌的改动仍然要 `Content-Type: application/json`（DELETE 也要）。**这一条与当初说好的不同**：说的是"请求体是什么类型由各路由自己管"，实际 JSON 检查还留在门卫里，因为现在每条路由都收 JSON；`push-to-server` 加第一条不收 JSON 的路由时再挪。
- 路由表多了一栏 `from`：`page`（只收自己页面或带令牌的设备的改动）或 `page or device`（另外也收**完全没有 `Origin` 头**、没有令牌的改动）。只有签发令牌的那一条是后者，有测试钉着"正好一条"。浏览器跨站 POST 一定带 `Origin`，而且不经预检发不了 JSON（这个服务端从不答应预检），那条路由也不往浏览器里存任何东西。**JSON 请求体是这条路由防线的一部分**，以后挪 JSON 检查时这一条不能松。
- `auth::decide` 没动，仍然只在 `admit` 里调用：一条路由需要什么，与来的人怎么证明自己无关。
- 设备最后一次使用的时间只在内存里（设备 id → 时间），重启就没了；读请求不写盘。

### 28.4 路由、命令行和网页

| 路由 | 需要 | from | |
|---|---|---|---|
| `POST /api/devices` | 什么都不要 | page or device | `{"login","password","name"}` → 201 `{"token","device_id","account"}`，不设 cookie。限速、哈希名额、唯一的那个 401 都与 `POST /api/session` 共用（同一个计数）。没有账号时 409；满 50 个时 409；名字不对 400，而且在看口令之前就答，不算一次猜口令 |
| `GET /api/devices` | 会话 | page | 自己的设备：id、名字、建立时间、最后使用时间或 null。没有哈希 |
| `DELETE /api/devices/{device_id}` | 会话 | page | 204。别人的设备、不存在的、不是 id 的，同一个 404。App 用自己的令牌删自己，就是登出 |

- "会话"这一档令牌也满足。管理员没有看别人设备的路由：重设口令就全停了。路由一共 24 条。
- `fotela device list [--login <登录名>]`、`fotela device revoke <device_id>`，只在没有服务端运行时能用，都认 `--json`。没有"建令牌"的命令：以后的 `fotela push` 走那条路由。
- 网页：登录后多一个"Devices"，对话框里一行一个设备，各带"Revoke"；名字用 `textContent` 放进去。登出或换人时列表清空。（2026-11-30 起是第 32 节的网页：设置里的"Devices"页，名字由 React 放进页面，用 `/api/v1/devices`。）

### 28.5 代理后面的限速，和排队的上限

- `--trust-proxy <地址>`（可以给多个）：连接的对端是其中之一时，限速用的地址取**最后一个** `X-Forwarded-For` 头的**最后一项**（那是这个代理自己加上去的，前面的都是客户端自己能写的）；没有、不是地址，就用对端。别的对端发来的这个头不看。不设的话，代理后面每个人都是代理的地址，限速实际按登录名锁。
- 等哈希名额的登录最多 32 个（`login_queue`，测试里经 `FOTELA_DEBUG_TUNING` 调）；再来的直接 503、`Retry-After: 1`，**不算一次尝试**。27.7 里"排队没有上限"那一条由此了结。

### 28.6 TLS：交给反向代理

手机上的 App 默认不说明文 HTTP，手机认的证书只有两种来路：一个公开的证书机构给家里自己的域名签的（要续期，那是出站连接，fotela 默认零出站），或者一个私有的证书机构、根证书装进每台手机。把 TLS 库编进 `serve` 这两样都解决不了，所以不做。走法：

```sh
fotela serve --listen 127.0.0.1:8470 --origin https://photos.example --trust-proxy 127.0.0.1
```

反向代理（与 fotela 同机或另一台）拿着证书，把 `https://photos.example` 转到上面那个地址，并在 `X-Forwarded-For` 里加上客户端的地址。代理在另一台机器上时 `--listen` 写 fotela 这台的局域网地址，`--trust-proxy` 写代理的地址。隧道要选 TLS 在家里终结的那种（计划 2 节的表）。

这条路 2026-11-30 走过一次，反向代理用的是 Tailscale serve：见 28.8。

### 28.7 验证

- 整套测试 876 个通过（2026-11-28，macOS）。这个变更新增的：协议 4 个（带设备的 golden、不带设备的文档与以前逐字节相同、不认识的键、调试输出）；账号存储 15 个；`origin.rs` 5 个；门卫的单元测试和进程内测试（`auth.rs` 10 个、`serve.rs` 11 个）；对着真的可执行文件的 `listen.rs` 15 个、`proxy.rs` 6 个、`devices.rs` 18 个、`device_cli.rs` 9 个、`remote.rs` 8 个、`accounts.rs` 新增 8 个、`page.rs` 新增 5 个。
- `accounts.rs` 把每一条路由以五种身份各问两遍，一遍带 cookie、一遍带令牌，状态和正文逐条相同（正文里只去掉 `last_used`、`op_id`、`seq`）；令牌加 cookie 在每条路由上都是 400，日志和 `accounts.json` 逐字节没变；编出来的令牌在每条路由上都是 401，`--no-login` 下也是。
- `remote.rs` 以 `--listen 0.0.0.0:0 --origin https://photos.example --trust-proxy 127.0.0.1` 起服务端，经回环带着 `Host: photos.example` 去问：浏览器登录（cookie 带 `Secure`）、设备登录后写一条操作、别的 `Host` 带着有效的 cookie 或令牌都是 403、别的站点的 `Origin` 带着 cookie 在写接口、设备路由和登录路由上都是 403、每个应答（200、400、401、403、404）都带安全响应头、没有任何 CORS 头。走完一整轮（浏览器登录、两台设备、使用、列出、撤销、改口令、再登录、输错口令的设备登录）之后，在数据目录的每个文件和服务端的全部输出里搜每一个口令、会话令牌和设备令牌，都没有。
- 网页在无头 Chrome 里走过一遍（合成的数据目录）：回环地址上没有警告；登录后"Devices"列出两台设备（其中一台的名字是 `<b>tablet</b>`，原样显示成文字，没有变成元素）；逐个撤销，列表变空后显示"No device is logged in."；登出后按钮消失；用局域网地址经 http 打开时登录表单上出现那行警告。全程没有页面错误。
- 各张卡的审查查出并改掉的：`Bearer` 后面为空被当成没带令牌（28.3，Opus 审查）；`devices.rs` 的一个测试失败时会把找到的秘密打印出来；`device_cli.rs` 的"设备不存在"只查了退出码。
- 整个改动另做了一次 `/security-review`（只读代码，没有运行）：没有达到"高"或"中"的发现。它试过并写明为什么不成立的：带着受害者 cookie 的请求绕过"自己页面"检查；别的站点的网页自己加 `Authorization: Bearer` 或 `X-Fotela-Request`（都要预检，服务端从不答应）；够得着时落回"谁都行"；令牌在撤销、改口令、停用之后还能用；签发与改口令之间的竞态；看到或撤销别人的设备；令牌或哈希出现在应答、日志或调试输出里；没有受信代理时伪造限速地址；`Host` / `Origin` 的比较和 DNS 重绑定；经设备名注入脚本。

### 28.8 没做的、没验证的

- **28.6 走过一次**（2026-11-30）：用户的 iPhone，Safari，验收库的克隆；`fotela serve --listen 127.0.0.1:8471 --origin https://<tailnet 的名字>:8444 --trust-proxy 127.0.0.1`，前面是 Mac 上的 Tailscale serve（公开机构签的证书，只在 tailnet 里，HTTP/2）。在 Mac 上经代理量过的：网页 200、证书有效、没有会话 401、`curl` 换的令牌读库 200、视频的一段 206、视频缩略图 200；用户在手机的"Devices"里撤销之后，同一个令牌 401。用户在手机上报的四处毛病在 32.5。**没试的**：家里局域网上的 Caddy 加私有的证书机构（手机装根证书）；代理在另一台机器上；Android。测试里的请求仍然都从回环进来。
- `serve` 自己的 TLS；令牌过期；只能上传或只管一个库的令牌；网页上显示一个码让手机扫；管理员看别人的设备。
- "被拒绝排队的登录不计数"靠读代码确认：那个 16 线程的测试证明了有 503，但它把锁定阈值设成了 1000，计不计数都不会锁。
- 带令牌的 DELETE 也要 `Content-Type: application/json`（28.3）。`GET /api/session` 带令牌时最后使用时间被记两次，无害。
- Windows 和 Linux 上这些代码还没有编译和运行过，要等 PR 的 CI；在 Windows 的 CI 机器上绑所有网卡是第一次。
- Firefox 没试过。

## 29. 文件锁靠不住的文件系统（2026-11-29，第一轮）

OpenSpec 变更 `lockless-filesystems`，计划 `docs/plans/lockless-filesystems.md`（v3）。目标是同一个数据目录能放在不止一种文件系统上：本机的磁盘、网络共享，以后还有别的。先做 NFS（v3/v4，Linux 客户端），SMB/CIFS 第二，FUSE 和对象存储不在范围内（那要一个新的 `BlobStore`，不是一种锁）。

今天唯一挡住第二个写者的是 `LOCK` 上的 `flock`。NFS 没有 `lockd`、v3 用 `nolock` 挂、重连丢了锁，这些情况下第二个进程不会得到一个干净的错误，而是成了第二个写者：两个进程往同一段日志追加（NFS 上 `O_APPEND` 跨客户端不是原子的）、往同一个暂存目录导入、改同一个 sidecar。索引也不能放在那里：WAL 模式的 SQLite 不能放在网络文件系统上。

**这一轮做了什么**（用户 2026-11-29 定的范围）：阶段 0 的测量脚本、阶段 A（锁的模式）、阶段 C（本机的缓存、检查文件系统）。**租约（阶段 B）还没有做**，要等阶段 0 在真的 NFS 上量出结果：租约接管的那一步靠 `create_new` 跨客户端是原子的，探测证明不了这一点。所以这一轮之后，NFS 上的数据目录**仍然不能用默认设置打开**，只是从"悄悄地不安全"变成了"说清楚为什么不行"。**2026-11-30 第二轮做了租约（阶段 B），见 29.9**：从那以后 NFS、SMB 上的数据目录用默认设置（`auto`，再加 `FOTELA_CACHE`）就以租约模式打开。

用户定的四处与计划不同：默认模式是 `auto`（计划是 `flock`）；探测只在不是本机磁盘时做（计划是每次独占打开都做）；信号用 tokio 的 `signal` 功能（计划是 `ctrlc`，随阶段 B 加）；`rustix` 是新的直接依赖（`statfs` 要用；它本来就经 `tempfile` 在依赖树里，许可证已经在允许单里，`deny.toml` 没动）。

### 29.1 文件系统是哪一种

`fotela_store::fs_kind(路径)`（`fskind.rs`）给出 `FsKind { family, name }`，`family` 是本机、NFS、SMB、FUSE、别的网络文件系统之一：

- Linux：`statfs` 的 `f_type`，取低 32 位后查表（NFS `0x6969`；SMB `0x517B`、CIFS `0xFF534D42`、SMB2 `0xFE534D42`；FUSE `0x65735546`；AFS、Ceph、9p、Coda、NCP、OCFS2、GFS2、Lustre 算别的网络文件系统；其余都算本机，名字是 ext4、xfs 这样的，不认识的写成十六进制）。
- macOS：`statfs` 的 `f_fstypename`（`nfs`、`smbfs`、`osxfuse`/`macfuse`、`afpfs`/`webdav`…）；不认识的名字而且没有 `MNT_LOCAL` 标志的，算别的网络文件系统。
- Windows 和别的平台：一律算本机，不警告。

测试经 `FOTELA_DEBUG_FSTYPE=data=<名字>,cache=<名字>` 把数据目录或缓存说成某一种（名字照 macOS 那张表认，外加 `fuse.shfs` 这类 Linux 的 FUSE 子类型）。

### 29.2 锁的模式

`FOTELA_LOCK` 取 `auto`（默认）、`flock` 或 `lease`：

| 数据目录在 | `auto` 得到 |
|---|---|
| 本机磁盘 | `flock`，与以前完全一样 |
| NFS、SMB/CIFS | `lease`（29.9；2026-11-30 之前拒绝打开，说租约还没有做） |
| FUSE | 拒绝（说不清它对锁、改名、刷盘做了什么）；设 `FOTELA_LOCK=flock` 可以试 |
| 不认识的网络文件系统 | 拒绝，要求用 `FOTELA_LOCK` 选一种 |

- 在不是本机磁盘的地方明着设 `FOTELA_LOCK=flock`：能打开，每次打开警告一次（`warning: … a flock there may not keep a second fotela process out`）。
- **记下来的模式**：第一次独占打开（拿到锁之后）把模式写进 `.fotela-lock/mode`，一行，例如 `flock`。以后：明着要的模式和记下的不同，拒绝，说出记下的模式和那个文件；`auto` 算出来的和记下的不同（比如目录换了挂法），也拒绝，**不改那个文件**（它证明不了另一种模式下没有进程在跑），说"什么都没在跑的时候删掉这个文件，就接受新的模式"。只读打开从不写这个文件。文件里是别的文字也拒绝。
- 本机磁盘上什么都不设：仍是 `LOCK` 上同一个 `flock`、同样的 250 毫秒、同样的"目录在用"那句话；新的名字只有 `.fotela-lock/mode` 和索引纪元的两个文件（29.3）。代码从 `instance.rs` 原样挪进了 `fotela-core/src/dirlock.rs`。

### 29.3 索引和缩略图在本机磁盘上

`FOTELA_CACHE` 指一个本机的文件夹，`db/` 和 `derived/` 放在 `<FOTELA_CACHE>/<instance_id>/` 下（按实例 id 分开，两个数据目录共用一个缓存也不会混）。不设时就是数据目录本身，与以前逐字节相同。

- 打开时先看缓存所在的地方（不设时就是数据目录）是不是本机磁盘，不是就在打开任何数据库之前拒绝，那句话里有 `FOTELA_CACHE`。所以**NFS 或 FUSE 上的数据目录不设 `FOTELA_CACHE` 一律拒绝**，不管锁的模式是什么。缓存本身放在网络文件系统上也拒绝。
- 这对现有的用法是一个改变：数据目录放在网络共享上（比如 macOS 上挂的 `smbfs`）、今天能用的，这之后要设 `FOTELA_CACHE` 才能打开。这是有意的。
- 缓存要放在不会被清掉的本机磁盘上；容器里临时的盘每次启动都要重建索引。
- `verify` 说到索引时，不设缓存仍写 `db/index.db`，设了写完整路径。
- **索引纪元**（用户 2026-11-29 定的，从阶段 B 提前到这一轮）。起因是量出来的一个后果：同一个数据目录用过两个地方的索引（先不设 `FOTELA_CACHE`、后来设了，或者反过来；两个缓存；两台机器各有各的缓存），回到那个旧的索引时它被当成是新的。导入不写日志，`index_is_stale` 只比库的集合和日志的位置，看不出来：在缓存里导入 3 张之后不设缓存再看，`status` 说 0 张，写命令打开一次也不会修好。做法：
  - 每次独占打开（拿到锁、探测之后）抽一个新的纪元（随机的 ULID，不走 `Env.ids`，所以测试里确定的 id 不受影响），**恢复之前**写进数据目录的 `.fotela-lock/index_epoch`，**恢复成功之后**再写进索引旁边的 `db/index_epoch`（缓存里，或者不设缓存时数据目录的 `db/`）。两个都是一行，经临时文件、刷盘、改名写下。
  - 打开时两个不一样就重建索引，记录是 "rebuilding the index: it is not the index the last writer of this data directory kept up to date (…)"。一边有一边没有也算不一样（比如删了 `.fotela-lock/`，或者换了一个新的缓存）；**两边都没有算一样**：这一轮之前的数据目录、`init` 之后还没有独占打开过的目录，都不会因此重建。
  - 恢复中途停下（出错或被杀）时数据目录那边已经是新的、索引那边还是旧的，下一次打开重建。先写索引那边就不行：重建途中死掉会留下两边相同、索引却是旧的。测试 `an_open_whose_recovery_fails_leaves_the_index_untrusted` 把这两步对调就失败。
  - 只读打开只比、不写：不一样时每个只读命令警告一次（"the index in … is stale"），`Viewer::open` 拒绝，`verify` 报 `index-stale` 警告（下一次启动会修好的那一类，与 `index-behind` 一样），同时不再拿条目数去比、也不做与重建的比较。
  - 代价：本机磁盘上每次独占打开也多写两个小文件（各一次 `fsync` 加目录的 `fsync`）。`serve` 启动时也写，算在它的第五样里（`.fotela-lock/` 下的锁状态）。
  - 阶段 B 的 `db/lease_epoch` 和租约记录里的 `index_epoch` 是同一件事的租约版：到时候租约模式下数据目录那一边换成上一条租约记录的 `index_epoch`，索引那一边仍是这个文件，值换成租约的纪元号。

### 29.4 检查文件系统（探测）

数据目录不在本机磁盘上（或者是租约模式）时，每次独占打开在拿到锁之后、恢复之前，在数据目录、`meta/`、`originals/` 和每个普通库已有的 `originals/<slug>/.staging` 里各做一遍：新建一个文件（`create_new`）、刷它、建第二个文件改名盖过第一个、刷目录，然后删掉。外部库的文件夹从不碰。只读打开从不探测。本机磁盘上什么都不做。

- 探测的文件叫 `.fotela-probe-<…>`；每次先删掉上次崩溃留下的同名文件，`meta/` 下隐藏的和不是文件夹的条目不当作库，所以一个遗留文件挡不住打开。
- 刷目录被拒绝、而且错误是"不支持"（`EINVAL`、`ENOTSUP`、`EOPNOTSUPP`）：`FOTELA_FS_CHECKS=warn`（默认）时警告一次，说出目录；`strict` 时拒绝打开。别的任何失败都拒绝打开，说出哪一项、哪个目录。
- 探测过的那次打开留一条记录："checked how the file system behaves (create, flush, rename, flush a folder)"。
- 探测证明不了 `create_new` 跨客户端是原子的，这要阶段 0 去量。

### 29.5 阶段 0：在真的 NFS 上量

`scripts/probe-nfs-target.sh <挂载上的目录> a|b [--rounds N]`，在两台挂着同一个导出的 Linux 机器上同时跑，一台 `a`、一台 `b`（两分钟之内先后启动），只在 `<目录>/fotela-probe/` 里写。它量：一台拿着的排他 `flock` 另一台拿不拿得到；`O_CREAT|O_EXCL` 跨客户端是不是原子的（两边抢同一批文件名，每一轮正好一边赢才算原子；一边赢了所有轮说明根本没有抢起来，算"说不准"。每一轮有自己的开始时刻，间隔 50 毫秒，两边各自再随机晚 0–20 毫秒，所以每轮先到服务器的是谁会变；只是同时开始的话，往返快的那台第一轮就领先，以后每轮都赢，见下面第一次运行。开始晚了的轮数会报出来）；改名盖过一个文件，另一台每次重新打开去读，有没有读不到或读到半截；文件和目录的 `fsync` 返回什么；挂载是不是 FUSE。`a` 打印并保存 `summary.txt`。退出码：0 都量到了而且安全，1 量到了不安全的，3 有说不准或出错的，2 用法、缺工具或另一台没来。量不到的从不算通过。

最早只在一个 Debian 容器里两个角色共用一个本地目录跑过（overlay，不是 NFS）：`flock` 拒绝、`create_new` 原子（2000 轮里 a 赢 997、b 赢 1003）、改名原子、两种 `fsync` 都正常、退出码 0。

**2026-11-29，在 Unraid 的 NFS 上量过（用户同意）。** 量的是"Unraid 的用户共享经 NFS 4.1"，不是 NFS 的一般情况：

- 服务器：Unraid 7.4.1（内核 6.18.64），一个用户共享（只放在缓存池上，池是 btrfs），为这次新开了 NFS 导出（和别的共享一样 `async`）。服务器那边经 `shfs`（FUSE）给出 `/mnt/user/<共享>`，客户端看到的是普通的 `nfs4`，"FUSE: 否"说的只是客户端。
- 客户端 `a`：一台 Proxmox 主机（内核 7.0.14-26-pve，Debian 13.8），经局域网（是不是有线没查），新挂一个临时挂载点，`hard,vers=4.1,actimeo=1`，挂上之后 `findmnt` 核对过。一次 `create_new` 中位数 2.0 毫秒。
- 客户端 `b`：这台 Mac 上一个用完即删的 OrbStack 虚拟机（Debian 13，内核 7.2.12-orbstack），同样的挂载选项。它到不了局域网（大概是 macOS 没给 OrbStack"本地网络"权限），所以走的是 Tailscale 到 Unraid；一次 `create_new` 中位数 13.8 毫秒。两边都用 NTP，时钟差在 ssh 往返之内（0.04–0.07 秒）。

第一次运行（原来的脚本）：`create_new` 说不准，a 赢了 2000 轮里的全部 2000 轮。不是时钟差（b 没报开始晚），是两边速度不同：两边按同样的顺序抢，快的那台第一轮之后就一直领先。脚本因此改成上面那样按轮定时、各自加随机延迟。其余各项和第二次一样。

第二次运行（改过的脚本），退出码 0：

```
mount:       nfs4 (FUSE: no) options: vers=4.1,hard
flock:       refused
create_new:  atomic (a won 1826, b won 174, neither won 0 of 2000 rounds; rounds started late: a 0, b 1)
rename:      atomic as seen from the other client (reads: gaps 0, torn 0, good 10000, failed 0 [-], new value seen 9993)
fsync file:  a: ok  b: ok
fsync dir:   a: ok  b: ok
```

这说明什么、不说明什么：

- `create_new`：一次运行，没有一轮两边都赢。从输赢的比例推算（两边各随机晚 0–20 毫秒，b 赢 174 轮），b 的请求平均比 a 晚到约 12 毫秒（延迟加时钟差，推算的，不是量的）；照这个推算，两边到达服务器相差不到 0.5 毫秒的大约 40 轮，不到 1 毫秒的大约 80 轮。所以结论是"一次运行、几十轮真正贴近的争抢里没有两边都赢"，D3 接管那一步靠它的做法在这个目标上暂时不用重新设计。按轮定时的做法只在这个平均差小于 20 毫秒的随机延迟时有效；差得更多时 a 又会每轮都赢，脚本会报"说不准"。
- `flock` 在两台之间是互斥的（NFSv4 把它当成整个文件的字节范围锁）。这仍然不是信 `flock` 的理由：服务器重启、客户端的租约过期之后锁会怎样，这次没量。
- 改名盖过：另一台 10000 次重新打开去读，没有一次读不到、读到半截。
- `fsync` 都返回成功，但导出是 `async`（Unraid 上每个导出都是）：服务器在数据落盘之前就回答提交成功，所以**服务器**崩溃或断电时客户端的 `fsync` 什么都不保证，那时 fotela 的写入顺序在这个共享上不成立；fotela 进程或客户端被杀不受影响。要把库放上去，导出应当是 `sync`；Unraid 上怎么设没有查过。这一点脚本量不出来，是从 `/etc/exports` 看到的。
- Synology 也有 NFS，没有量。

### 29.6 部署

```sh
# 运行 fotela 的那台机器的 /etc/fstab
nas:/export/photos  /srv/fotela-data  nfs  hard,vers=4.1,actimeo=1,noatime  0 0

export FOTELA_DATA=/srv/fotela-data
export FOTELA_CACHE=/var/lib/fotela-cache   # 同一台机器上、重启后还在的本机磁盘
fotela init /srv/fotela-data                # 第一次；init 也要设 FOTELA_CACHE，不设就拒绝
fotela serve
```

`FOTELA_LOCK` 不用设：`auto` 在 NFS 上就是租约（29.9）。挂载要用 `hard`（`soft` 在导入中途可能给出 `EIO`，写入线程就此停下；`hard` 在服务器不在时卡住，看门狗把它变成"租约丢了"，而不是第二个写者）；`actimeo=1` 让观察租约的那一方不会从属性缓存里读到旧的记录。服务器的导出要是 `sync`，否则服务器断电时 `fsync` 不算数（29.5）。

2026-11-30 之前（没有租约的版本）只能明着设 `FOTELA_LOCK=flock`、风险自负；那样记下的模式是 `flock`，换成租约要停掉所有进程、删掉 `.fotela-lock/mode`。

换模式：停掉所有用这个目录的进程，删掉 `.fotela-lock/mode`，用新的模式打开。从备份恢复之后删掉 `.fotela-lock/` 和缓存。

### 29.7 验证

2026-11-29，本机（macOS arm64）：

- 整套测试 935 个通过，0 个失败（以前 876 个；新增 59 个：`fotela-store` 的 `fskind` 2 个、`lock_state` 4 个、`tests/probe.rs` 10 个；`fotela-core` 的 `tests/cache.rs` 9 个、`tests/lock_modes.rs` 14 个、`tests/index_epoch.rs` 10 个；`fotela` 的 `tests/locking.rs` 10 个，对着真的可执行文件）。`index_epoch.rs` 里把比较改成永远"一样"，10 个里 6 个失败；把两次写的先后对调，恢复失败的那个失败。原有测试改了两处：`lock_modes.rs` 里 `.fotela-lock/` 现在有两个文件；`originals_bounds.rs` 比较 `db/` 时不算 `index_epoch`（`serve` 启动时写它）。`cargo fmt --all --check`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`、`cargo deny check` 都通过。
- `equivalence` 的长跑通过（release 构建）：加索引纪元之前 1014 秒，加了之后又跑一遍 1065 秒。打开和恢复的路径改了，"实时的索引等于重建的索引"仍然成立。
- 什么都不设时，本机磁盘上的行为没变：原有的测试一个没改（只给测试用的环境加了 `..Env::default()`），`fixtures/plain-v1/` 照样读得出来，"目录在用"那句话逐字相同。
- 文档里的命令对着一个临时目录跑过一遍：本机磁盘记下 `flock`；`FOTELA_CACHE` 把 `db/`、`derived/` 放到 `<缓存>/<instance_id>/`；假装成 NFS 而不设缓存，拒绝并说出 `FOTELA_CACHE`；设了缓存、`auto`，拒绝并说怎么办；明着设 `flock`，警告、探测、能用；`FOTELA_LOCK` 写错，退出码 2。
- Linux（OrbStack 的 Debian 容器，arm64，以 root 运行）：`clippy -D warnings` 通过，这是 `statfs` 那一支第一次编译；整套测试 928 个通过、1 个失败（加了索引纪元之后 939 个通过，还是那 1 个失败）。失败的是 `crash.rs` 的 `a_server_that_cannot_write_the_journal_answers_with_an_error_and_stops`：它把日志段设成只读，root 不受权限限制，写入照样成功。同一个测试程序在同一个容器里换成普通用户（`setpriv --reuid=65534`）跑就通过，所以与这个变更无关；以后在容器里跑整套测试要用普通用户，或者记着这一个。
- 各张卡的审查查出并改掉的：阶段 0 的脚本里两边抢 `create_new` 根本没有同时开始（一边赢了全部 300 轮），改成约好同一时刻开始，之后 2000 轮里 a 赢 997、b 赢 1003；它的退出码里"不安全"会被"说不准"盖掉；`meta/` 下的条目判断不是文件夹时没有跟着符号链接走（一个是链接的库会悄悄消失）；`FOTELA_CACHE` 不是合法 Unicode 时会被悄悄忽略。

### 29.8 没做的、没验证的

- 租约（阶段 B）2026-11-30 做了，没做的和没验证的见 29.9 末尾。
- 索引纪元管不到这一轮之前的 fotela：它不看也不写纪元，只用数据目录里的索引。用过 `FOTELA_CACHE` 之后再拿旧版本打开，它仍会把数据目录里那个旧索引当成新的。反过来（旧版本写过之后再用这一轮的打开）没有问题：旧版本改的就是数据目录里那个索引，两边的纪元也没动。没有它，NFS 上只能明着用 `flock`、风险自负。
- 阶段 0 只在一个目标上量过一次（2026-11-29，Unraid 的用户共享经 NFS 4.1，29.5）：Synology、别的 NFS 服务器、NFS 3 都没量；服务器重启、网络断开时锁和租约怎样没量；导出是 `async`，服务器断电时 `fsync` 不算数。fotela 自己一次都没有在 NFS 上运行过，只有这个脚本。
- 回环 NFS 的测试脚本（`scripts/test-nfs.sh`）、在真的目标上的验收（计划 13 节）。
- SMB/CIFS 只认出了类型，没有测过它的行为。
- Windows 上一律算本机磁盘，网络盘也认不出来。
- Linux 上 `statfs` 那一支只在 arm64 的容器里编译和跑过（overlay 被认成本机），没有在真的 NFS 挂载上调用过。

### 29.9 租约（阶段 B，2026-11-30）

用户 2026-11-30 定开工，在阶段 0 量过 Unraid 的 NFS 之后（29.5：`create_new` 跨客户端是原子的，接管那一步不用重新设计）。照 OpenSpec `design.md` 的 D3–D9 做，与它不同的地方在本节最后。代码：`fotela-core/src/lease.rs`（记录、观察、拿租约、心跳、看门狗、释放），`fotela-store/src/fence.rs`（栅栏），`fotela-store/src/lock_state.rs`（租约文件的读写），`fotela-core/src/dirlock.rs`（租约模式怎么拿锁），`crates/fotela/src/signals.rs`（信号）。没有动磁盘格式、`SCHEMA_VERSION`、`THUMB_VERSION`。

**记录。** `.fotela-lock/lease.<纪元>`，一个 JSON，例如

```json
{"v":1,"epoch":7,"kind":"writer","seq":41,"owner":{"host":"nas","pid":1234,"started":"2026-11-30T09:00:00Z","command":"serve"},"previous":{"epoch":6,"owner":"nas:1200"},"index_epoch":7,"released":false,"checksum":"<前面这些的 BLAKE3>"}
```

只经"临时文件、刷盘、改名盖过"重写，所以读到的要么是旧的要么是新的。`kind` 是 `writer` 或 `reader`；`owner` 只用来在消息里说是谁；`index_epoch` 是这个写者恢复完之后用的那个索引的纪元，恢复完之前是 `null`，读者照抄上一个记录的；`released` 由正常退出写上。校验和不对、空的、半截的记录一律当成"读不懂"。

**怎么判断持有者不在了。** 不比时钟，只看字节变没变：每次按路径重新打开去读最新的那个记录（NFS 的 close-to-open 会重新验证），大约每 1/60 个寿命读一次；`released` 是真的就马上接管；至少三次、跨过一整个寿命（60 秒）都是同样的字节，才算没人了；字节变了就是有人拿着，拒绝，说出主机、进程号、开始的时间和命令。某一次读失败或者比寿命的 1/6（10 秒）还慢，从头再看，三次都这样就以"cannot observe the lease"结束，所以服务器重启时卡住的 `hard` 挂载不会被当成"没人了"。空的、半截的、读不懂的记录也是看满一个寿命才算没人，不会更早。等待期间大约每 10 秒说一次"waiting up to N s to see whether `fotela serve` on nas (process 1234, started …) is still running"。

**拿租约。** 列出 `lease.*`（名字不对的不算；读不了的仍按编号算），最大的是 N；看 N（上一段）；有人拿着就拒绝；没人就用 `create_new` 建 `lease.<N+1>`，已经有了（别人抢先）就回去看它，三次都抢不到就报错；写进记录（写者的 `index_epoch` 是 `null`）；删掉比 N+1 小 3 以上的旧记录（最大的永远不删，纪元号不会重用），删掉别的进程留下的临时文件；起心跳和看门狗两个线程。之后才探测、恢复。

**心跳和看门狗。** 心跳每 1/3 个寿命（20 秒）：先列目录，有比自己大的纪元就算丢了；再读自己的记录，不在了或者不是自己上次写的字节（有人删了 `.fotela-lock/`）也算丢了；然后 `seq` 加一重写。写失败本身不算丢，由看门狗定：它每 1/12 个寿命（5 秒）看一次，心跳超过半个寿命（30 秒）没成功过就算丢了。心跳可能卡在 `hard` 挂载里，看门狗不会。

**栅栏。** `PlainStore` 拿着一个共享的标志，每个写真相的方法一开头查一次（`stage`、`commit`、`restore`、`delete`、`clear_staging`、`put_sidecar`、`delete_sidecar`、`journal_recover`、`journal_append`、`journal_seal_segment`、`put_doc`、`delete_doc`、`create_library`），关了就返回 `StoreError::Fenced`。表格测试 `a_lost_lease_refuses_every_truth_writing_method_and_changes_nothing` 把两个 trait 的每个方法都列成"有栅栏"或"只读"，以后加的写方法漏不掉。栅栏有两种关法：**租约丢了**（最终的，说明另一个进程可能接管了，消息说已经在路上的写可能弄坏了日志、`fotela verify` 能看出在哪）；**信号要停**（下面）。写入线程在栅栏关了之后不再跑任何活；监视目录删源文件之前再查一次，关了就留下文件（报告里算 failed，下次启动再试）。已经交给内核的写挡不住（G3）。

**索引跟着租约。** 恢复完之后写 `db/lease_epoch`（缓存里，索引旁边）= 自己的纪元，并把记录的 `index_epoch` 改成它。下一个写者打开时比较上一个记录的 `index_epoch` 和自己缓存里的 `db/lease_epoch`：不一样、缺了、是 `null`、上一个记录读不懂，都重建索引。29.3 的索引纪元那一对文件照样写、照样比，两个里有一个说要重建就重建（OpenSpec D12 说租约那一个替代它；留着它是为了换回 `flock` 模式之后也不会信错索引）。

**读者也拿租约。** 只读打开（`verify`、`status`、`Viewer::open`）拿一个 `kind: "reader"` 的租约，照抄上一个记录的 `index_epoch`，不探测、不恢复、不写 `db/lease_epoch`；上一个记录的 `index_epoch` 和缓存里的 `db/lease_epoch` 不一样就拒绝，叫先跑一个会写的命令（还没有任何租约记录的目录也算不一样）。代价照 D8 说的：租约模式下两个只读命令不能同时跑；读者崩溃之后下一个打开要等一个寿命。`Viewer::beside` 不拿任何东西，和以前一样。

**`flock` 是第二道门。** 租约模式下还对 `LOCK` 拿一个尽力而为的 `flock`（写者排他、读者共享）。文件系统没有锁（`ENOLCK`、`EOPNOTSUPP`/`ENOTSUP`）不算错；被占着就在 250 毫秒之后拒绝，从最新的记录里说出是谁。所以同一台机器上（以及像 29.5 的 Unraid 那样跨客户端也认 `flock` 的服务器上）第二个进程马上被拒，不用等心跳。测试用 `FOTELA_DEBUG_FSTYPE=…,flock=none` 关掉这道门，只靠租约。

**信号。** 只在拿到租约时装（`Env.on_lease` 告诉命令行），本机磁盘上一切照旧。第一次 SIGINT 或 SIGTERM：关上栅栏（"stopping"）；`serve` 和 `watch run` 停写入线程（在另一个线程上做，好让第二个信号还能听见），写入线程丢掉 `Instance` 时就在最后一次写之后写上 `released`，进程以 0 退出；只读命令马上释放，以 130 退出；别的命令在下一次写的时候失败（"fotela is stopping"），退出时释放。第二个信号马上以 130 退出，不释放，下一个打开要等一个寿命。用的是 tokio 的 `signal` 功能（多了 `signal-hook-registry`，MIT/Apache-2.0，用户 2026-11-29 同意，`cargo deny` 通过）。

**丢了租约的 `serve`。** 每秒查一次，丢了就说原因、停写入线程（最多等 5 秒，可能卡在挂载里）、以 1 退出；不重新拿，也不退回 `flock`。`watch run` 一样。释放不等心跳线程结束（它可能卡在 `hard` 挂载里），丢了的租约不写 `released`。

| 情况 | 本机磁盘 | 租约模式 |
|---|---|---|
| 写者在跑时被拒，同一台机器 | 250 毫秒 | 250 毫秒（`flock` 那道门） |
| 写者在跑时被拒，另一台机器、服务器不管锁 | — | 最多一个心跳间隔（20 秒） |
| `kill -9` 之后再打开 | 马上 | 一个寿命（60 秒）加最多一次读 |
| Ctrl-C 之后再打开 | 马上 | 马上（释放了） |

**测试用的开关**（都不给用户）：`FOTELA_DEBUG_TUNING` 的 `lease_ttl_ms`（心跳、读的时限、看门狗都按它算；给用户的寿命是常数 60 秒）；`FOTELA_DEBUG_FSTYPE` 的 `flock=none`；`FOTELA_FAILPOINT=<点>:pause=<毫秒>`（在那里停一会再接着走，用来在写到一半时发信号）。

**与 OpenSpec `design.md` 不同的地方**：栅栏多了"stopping"这一种（信号用它让释放排在最后一次写之后）；索引纪元那一对文件在租约模式下也留着（上面）；还没有任何租约记录的目录，读者拒绝打开；监视目录里留下的文件报告为 failed 而不是 skipped（下次启动会再试，接管的那个进程正好需要）；释放不 join 心跳线程。

**验证**（2026-11-30，本机 macOS arm64）：整套测试 1059 个通过（以前 1014 个，新增 45 个：`lease.rs` 的单元测试 17 个，在内存里、用假的时钟测观察的规则，在真的文件上用 0.6 秒的寿命测心跳、看门狗、抢同一个纪元；`fotela-store` 4 个；`fotela-core/tests/lease.rs` 14 个；`crates/fotela/tests/lease.rs` 10 个，对着真的可执行文件发真的信号、真的 `kill -9`；两个原来钉住"租约还没做"的测试换成了"租约能用"）。三个新的测试程序在一个 release 构建同时跑着的时候各连跑 20 次，0 次失败。`cargo clippy -D warnings`、`cargo fmt --check`、`cargo deny check` 都通过。Linux（OrbStack 的 Debian 容器，arm64，以 root 运行）：`fmt`、`clippy -D warnings` 通过，整套测试 1063 个通过、1 个失败，失败的还是 29.7 说的那个以 root 运行才失败的 `crash.rs` 测试；租约的测试、信号都在 Linux 上过了。`equivalence` 的长跑通过（release 构建，1281 秒；机器同时在跑别的测试，平常约 1000 秒），写入线程的循环和存储层的栅栏改了，"实时的索引等于重建的索引"仍然成立；它跑的是评审之后改释放和信号那两处之前的代码，那两处只在租约模式下走到，长跑不走。CI（PR #31）：Windows 的 clippy 先后报了两处只在 Windows 上才是死代码或多余判断的地方，都改了。

**回环 NFS**（任务 8.1，2026-11-30）：`scripts/test-nfs.sh`（Linux，root，要内核的 NFS 服务器在跑）把一个新的临时目录经 NFSv4 导出给 localhost（`sync` 导出），挂两次，都是 `hard,vers=4.1,actimeo=1`，第二次加 `nosharecache`（缓存各是各的，权当第二台机器），设 `FOTELA_TEST_NFS=works` 跑 `crates/fotela/tests/nfs.rs`，最后不管成败都卸载、取消导出、删掉。测试不假装：没有 `FOTELA_DEBUG_FSTYPE`，`statfs` 自己认出 NFS，`auto` 自己选了租约，打开时的探测对着服务器跑。4 个测试：在 NFS 上导入、`serve`、看原图、`verify --full`；第二个 `serve` 被拒并说出第一个；`kill -9` 之后经第二个挂载接管（读者等满一个寿命后因为索引不是它见过的而拒绝，写者接管并重建）；SIGTERM 释放，重启很快。在一个用完即删的 OrbStack Debian 虚拟机里（arm64，内核 7.2.12，rustup 装的 Rust 1.100.1）连跑 10 次都过，每次约 3 秒。**发现**：经同一个挂载，`flock` 在 0.25 秒拒绝第二个；经 `nosharecache` 的第二个挂载（同一个内核），`flock` 不冲突，只靠租约，3 秒的寿命下 0.78 秒拒绝（一个心跳之内，符合要求）。29.5 的 Unraid 上两台真机器之间 `flock` 是冲突的，所以这是同一个内核里两个挂载的样子，不是 NFS 的一般情况；它正好让租约在真的 NFS 上单独被测到。不带 `FOTELA_TEST_NFS` 时这 4 个测试打印 `NOT TESTED` 并通过（CI 的 Linux 就是这样；这个文件只在 Linux 上编译）；带了而目录不在 NFS 上就失败。

**这一节的命令跑过一遍**（任务 8.5，2026-11-30，同一台虚拟机里的回环 NFS，挂载选项照 29.6 加 `noatime`）：`init`、`library create` 不设 `FOTELA_CACHE` 都拒绝、说出 `FOTELA_CACHE`；`FOTELA_CACHE` 在 NFS 上拒绝；照 29.6 打开，模式记成 `lease`，导入、`serve` 正常；`serve` 在跑时 `status` 被拒、说出 `fotela serve` 的主机和进程；Ctrl-C 以 0 退出、写上 `released`，接着的 `status` 0.14 秒打开；`kill -9` 之后的 `status` 等了 61 秒，每约 10 秒说一次在等谁；换一个新的缓存，读者拒绝、叫先跑会写的命令，`repair` 重建，之后读者能开；`FOTELA_FS_CHECKS=strict` 通过；明着设 `FOTELA_LOCK=flock` 因为记下的是 `lease` 而拒绝；删掉 `mode` 换成 `flock`，再用 `auto` 打开拒绝、文件没动，删掉 `mode` 再开又是 `lease`；删掉 `.fotela-lock/` 和缓存（当作从备份恢复），下一次打开重建，`verify --full` 0 错误 0 警告。

**真机验收**（任务 8.6，2026-11-30，用户同意）。数据在 Unraid 的一个用户共享上（NFS 4.1，`hard,vers=4.1,actimeo=1,noatime`，服务器那边是 `shfs`、导出是 `async`）。机器 1 是一台 Proxmox 主机（x86_64，release 构建，经局域网）；机器 2 是 Mac 上的 OrbStack 虚拟机（arm64，debug 构建，经 Tailscale）。各有自己的缓存，寿命是真的 60 秒，图片都是合成的：

| 做了什么 | 量到的 |
|---|---|
| 机器 1 `init`、建库、导入 100 个文件（6.3 MiB） | 默认设置就是 `lease`；导入 0.98 秒 |
| 机器 1 在 `serve`，机器 2 跑 `serve`、`verify`、`status` | 都以 2 退出，0.93、0.43、0.39 秒，说出 `fotela serve` 在机器 1 上的进程和开始时间 |
| `kill -9` 机器 1 的 `serve`，机器 2 用空的缓存 `repair` | 65 秒之后接管并重建；两边时间线的 100 项（id 和名字）一样；`verify --full` 0 错误 0 警告 |
| 机器 2 导入 40 个文件（320 MiB），暂存了 8 个时，用它自己的防火墙丢掉到 Unraid 的所有包 150 秒 | 机器 1 在断开后 160 秒接管，**那时网络已经恢复了 10 秒**，所以又做了下一行 |
| 同样（暂存了 6 个时），丢 330 秒 | 机器 1 在断开后 **154 秒**接管，机器 2 还断着；网络恢复后 12 秒，机器 2 的导入以 2 退出，说丢了租约、什么都不再写 |
| 之后 | 100 个原图、100 个 sidecar、暂存目录是空的，`verify --full` 0 错误 0 警告 |

**断网的持有者，比一个寿命慢**：154 秒 = 服务器放掉它的锁的约 90 秒 + 观察 60 秒。断开后 88–93 秒之前，机器 1 的每次打开都被 `flock` 那道门拒绝，说的是那个已经断开的导入；Unraid 的 `nfsv4leasetime` 是 90 秒，对得上。另外，机器 1 断开后的第一次打开会卡住：第二次断网里卡了约 59 秒才被拒绝，内核栈停在 `nfs4_do_open`（打开一个文件，客户端在重试服务器的回答）；第一次断网里记录显示它在开始观察之前花了 99 秒。**卡在哪个文件、服务器为什么让它等，没有查**（猜是收回机器 2 的委托）。两次之后数据都是完好的；看到的影响只是要等多久。

**这次没有量到的**：断网时机器 2 的导入还在暂存，**一个文件都没有提交**，所以"断在写 sidecar 或追加日志的半路"没有试过；`kill -9` 时 `serve` 是闲着的；机器 2 的看门狗在 30 秒关上栅栏这件事，只看到了结果（导入失败），没有看到时刻；断的是机器 2 这一侧（机器 1 的新挂载与别的程序的挂载共用到 Unraid 的连接，不能在那里断）；服务器重启、持有者断电没试。第一次断网的脚本报的导入退出码 0 是脚本的错（取的是 `date` 的），第二次的 2 才是真的。

**没做的、没验证的：**
- 信号只在 Unix 上测过；Windows 上只有 Ctrl-C，没测。
- 寿命 60 秒是不是够（慢的 NFS 服务器可能要 90 秒，开放问题 2）、读者的租约值不值（开放问题 3）都没有真实数据。
- SMB 照样走租约，但它的 `create_new` 跨客户端是不是原子的没量（开放问题 4）。

---

## 30. 上传接口（2026-11-29）

OpenSpec 变更 `upload-api`（计划 3.2、3.17）。之前没有任何路由收一个文件。手机 App 的第一件事是自动备份（D4、P9），iOS 26.1 起苹果的后台上传扩展替 App 把照片传走，锁屏时也传；它决定了接口的样子：一个资源一个请求，请求体就是文件的字节，App 只读得到响应头，只有服务端支持 IETF 的续传协议并发 `104 (Upload Resumption Supported)` 时才会断点续传。iOS 27 换成异步的 `PHBackgroundResourceUploadJobExtension`，服务端这一侧的要求没变（苹果那篇文章已经按 27 改写，仍要 `OPTIONS` 和 `104`）。网页和以后的 `fotela push` 用同一个接口。

用户定的（2026-11-29）：只做服务端的路由（`fotela push` 和加密的暂存留在 `push-to-server`，P5；网页的上传界面留在 `pwa-upload`）；Live Photo 的两半由客户端用分组键标出来；库里只记"是上传来的"，哪个账号、哪台设备只进日志；一开始就做断点续传，发真的 `104`；上传就是暂存的文件，不另设一个存放区；清除过的内容拒收，并在"缺哪些"的回答里列出来；代理推荐 Caddy。其余是实现时定的，写在 OpenSpec 的 `design.md` 里（第 7 到 27 条）。

### 30.1 路由

都在 `/api/v1/` 下：这是第一批装在手机上的 App 会依赖的路由，以后的 `app-interface` 定版本的总规则，照收这几条。

| 方法和路径 | 要什么 | 请求体 | 回答 |
|---|---|---|---|
| `OPTIONS /api/v1/libraries/{slug}/uploads` | 不要 | 空 | `200`，`Upload-Limit: 107374182400`（苹果文章里的写法，一个数） |
| `POST /api/v1/libraries/{slug}/uploads` | 这个库的写权限 | 文件 | 说续传协议的客户端先收到一个 `104`；最后 `201`（导入了、已经有了、等另一半），`200`（声明的哈希库里已有，读完请求体丢掉之后才回答），`422`（不是照片或视频、清除过的内容），`400`、`411`、`413`、`507`、`503` |
| `HEAD`/`GET /api/v1/uploads/{id}` | 建它的那个账号，仍要写权限 | 空 | `204`，`Upload-Offset`、`Upload-Complete`、知道时 `Upload-Length` |
| `PATCH /api/v1/uploads/{id}` | 同上 | 文件 | 从 `Upload-Offset` 接着收；位置不对 `409` 并给出对的位置；超出上传声明的长度 `400`；剩余空间不够 `507` |
| `DELETE /api/v1/uploads/{id}` | 同上 | 空 | `204` |
| `POST /api/v1/libraries/{slug}/has` | 这个库的写权限 | JSON | `{"hashes": [...]}`（最多 1000 个）换 `{"missing": [...], "purged": [...]}` |

请求头：`Fotela-Name`（必须，百分号编码的 UTF-8，解码后 1 到 255 字节，不能有 `/`、`\` 或控制字符；只当原始文件名用，从不进路径）、`Fotela-Content-Hash`（可选，BLAKE3，收完核对，不一致 `400` 并丢掉）、`Fotela-Group` 和 `Fotela-Parts: 2`（Live Photo）、`Content-Length`（必须，分块传输 `411`）、`Upload-Complete: ?1|?0` 或苹果例子里的旧名字 `Upload-Incomplete: ?0|?1`（都不带算完整）、`PATCH` 的 `Upload-Offset`。最后的回答在响应头里带 `Location`（绝对地址，取请求的 `Host` 对上的那个 `--origin`）、`Upload-Offset`、`Fotela-Outcome`（`imported`、`duplicate`、`held`、`skipped`）、有资产时 `Fotela-Asset`，JSON 正文再给一遍。导入失败的细节（可能含数据目录里的路径）只进服务端的日志，回答里是一句笼统的话。

同时最多收 8 个请求体（`PATCH` 也算），再来的 `503` 加 `Retry-After: 30`。一个文件最多 100 GiB；第一个字节之前先看原图所在的盘剩多少（只在 Unix 上，`statvfs`），不够 `507`。

### 30.2 断点续传和 `104`

**hyper 发不了 1xx。** hyper 1.13 的服务端把处理函数返回的 1xx 换成 500 并断开（`proto/h1/role.rs`）；它自己唯一会写的中间回答是 `100 Continue`，做法是在最后的回答之前把那几个字节放进输出。服务端的 1xx 支持在 hyper 那边只是一个从 2024-12 开着的原型（PR #3815），要先过设计提案（#2426）。所以 `serve` 在连接这一层做同样的事（`crates/fotela/src/interim.rs`）：自己的 axum `Listener` 给每个连接包一层 `InterimStream`，处理函数经连接信息里的 `Interim` 把一个完整的中间回答排进队列、叫醒连接的任务；hyper 每转一圈都刷一次连接（`dispatch.rs` 的 `poll_loop`），队列里的字节就在 hyper 下一次写之前出去。成立的理由：hyper 的每次写都整个收下，所以队列总停在 hyper 某一次写的末尾；处理函数在跑的时候 hyper 对这次交换只会写一个完整的 `100 Continue`；HTTP/1.1 在这次的回答写完之前不开始下一次交换；只有上传的处理函数、在返回之前发。

**试做的结果**（2026-11-29）：`interim.rs` 里 6 个看线上字节的测试，连跑 30 次都过：一个 `104` 然后 `201`；客户端还扣着 8 MiB 请求体的一半时就收到了 `104`；带 `Expect: 100-continue` 时 `100` 和 `104` 都完整地在 `201` 之前；同一连接的下一个请求、别的请求都没有 `104`。所有连接（包括测试里的服务端）都走这一层，`login.rs`、`devices.rs` 从 `Peer` 拿客户端地址。还有一种情形上面的理由盖不住：客户端把上传排在一个很大的回答后面一起发（流水线），自己又读得慢，hyper 已经把那个回答整个放进了它自己的缓冲、却还没交给这一层（这一层的队列超过 256 KiB 时会让它等），就会去读下一个请求；这时排进来的 `104` 会落在那个回答的中间。所以 hyper 被叫停之后、下一次刷新之前（hyper 只在自己的缓冲空了才刷这一层），`send` 不排、返回 `false`，那个上传只是拿不到续传的提示。有一个流水线的测试（4 MiB 的回答后面跟一个上传，客户端先不读），没出过问题，这个保护是防万一的。

**只对说续传协议的客户端发 `104`**：请求带 `Upload-Complete`、`Upload-Incomplete` 或 `Upload-Draft-Interop-Version` 才发（苹果的带 `Upload-Incomplete`）。原因见 30.8：nginx 作为反向代理把上游发来的 `104` 当成最后的回答（它自己能发任何状态码；转发中间回答只认 `103`），不认识这个协议的普通客户端在 nginx 后面会一个回答都拿不到。每个请求只发一个 `104`（Go 的客户端最多收 5 个中间回答），不发带进度的。

**位置只在落盘之后才说**：收的那一方每 16 MiB 和每次请求结束（正常结束、出错、被后来的请求接管、断开）都先刷文件、再把位置写进状态文件，`HEAD` 只报写下来的位置；`serve` 启动时把每个没收完的上传截回它记下的位置。客户端断开时 axum 会丢掉处理函数，所以请求体由一个单独起的任务收，处理函数只等它的结果；同一个上传来了新的请求（`HEAD`、`PATCH`、`DELETE`）就先让旧的那个停下、记下位置，再接着办（手机断网重连时服务端往往还没发现旧连接断了）。

**"已经有了"在读完之后才回答**：试做时，客户端还在发 50 MiB 的时候提前回 `200`，curl 读到了回答却接着报 "Send failure: Broken pipe"（直连，3 次都是），经 Caddy 的 HTTPS/HTTP2 三次里有一次拿到的是 `502`。所以声明的哈希库里已有时，服务端把请求体读到底、丢掉，再回 `200 duplicate`；这种请求不建上传、不发 `104`，断了就整个重发。

### 30.3 上传就是暂存的文件

没收完的上传放在库自己的暂存目录里：`originals/<slug>/.staging/u-<id>.upload`（字节）和 `u-<id>.json`（状态：建它的账号、名字、声明的长度和哈希、分组、时间、记下的位置、是否收完、收完后的哈希）。导入自己的暂存文件是 `s-` 开头。`clear_staging` 每次打开时只删不是 `u-` 开头的，所以等另一半的那一半重启后还在。它们不是真相：暂存目录是点开头的，原图清单、`verify`、重建都跳过它；删掉它只丢掉还没导入的上传，客户端会重发（`HEAD` 答 404）。只有存储层拼这些路径，上面只拿 `UploadId`（128 位随机数，32 个十六进制字符）。

收完之后，写入线程用导入自己的批次导入它（`Instance::complete_upload` → `import_uploads`）：存储层把它变成一个 `Staged`（读一遍算哈希和长度），**第一步不复制**，后面照旧：刷盘、改名到最后的路径、sidecar、索引。字节只写一次。sidecar 的 `sources` 是 `[{kind: "upload", at}]`，这是一个已有字段的新值，sidecar v1 没变。

哈希在任何东西挪动之前先写进状态文件；状态文件要等这一批的 sidecar 和索引都写完才删。于是"改名到位之后、写 sidecar 之前"死掉的那个窗口（每次导入都有）也补上了：清扫找到一个收完了、字节却不见了的状态文件，先问索引有没有这个哈希（有就只删状态文件），没有就按哈希的前 8 位在原图里找到那个文件（Live Photo 的视频按它图片的文件名找），照 `repair --adopt-orphans` 的做法给它写 sidecar，来源是 `upload`。

写入线程里关于上传的任何事都不是 `Err`：字节读不了是 `Failed`，库没了或是外部库是 `Rejected`；只有写真相失败才是 `Err`（服务端照旧停下）。

### 30.4 Live Photo 的两半

苹果把一张 Live Photo 的图片和视频当成两个资源、两个请求传。客户端给两个请求同一个 `Fotela-Group` 和 `Fotela-Parts: 2`；先收完的那一半答 `held`，等另一半收完，两个作为一个单元导入，像 `import` 配对一样变成一个带 `live_video` 的资产。"另一半收完没有"和导入是同一个写入线程的任务，两半同时收完也不会都被搁着。分组键只在同一个库、同一个账号里算数。另一半 24 小时没来，这一半单独导入。没选这条路：各自导入、以后按内容标识符合并（每次合并要改写两个 sidecar、留一个存根、整库重建索引）。

一半已经在库里（`duplicate`）时，另一半单独导入：把它并进已有的资产就是一次合并，这个变更不做。一张 Live Photo 的图片和视频提交之间死掉，两半会成为两个资产（窄窗口，接受）。

### 30.5 去重和清除过的内容

`has` 告诉客户端库里缺哪些、哪些是清除过的。像监视目录一样，上传不会把人清除掉的东西带回来：清除过的内容答 `422 skipped` 并说明原因，`has` 把它列进 `purged`，客户端就不会每次备份都再传一遍。要故意找回，仍用 `fotela import`。回收站里的内容不一样：上传会把它放回来，`has` 把它列进 `trashed`（2026-11-30，33.5）。

### 30.6 清扫

`serve` 启动时和每小时（`upload_sweep_every_ms`）经写入线程清扫一遍（`Instance::sweep_uploads`）：启动时先把没收完的截回记下的位置；收完却没导入的导入（收完最后一个字节、导入之前死掉，什么都不丢）；等另一半超过 `upload_pair_wait_ms`（24 小时）的单独导入；没收完、`upload_abandon_ms`（7 天）没动过的删掉；只有字节没有状态文件的删掉；收完了、字节不见了的走 30.3 的补 sidecar。每小时那一次不碰 `upload_recent_ms`（1 分钟）之内改过的已收完的上传（一对里任何一半是刚改过的，整对都不碰）：那是刚收完、它自己的请求马上就要导入的，清扫抢先导入的话，那个请求会发现上传不见了、给一个导入了的照片答 500；启动时那一次不等（上一个进程的请求已经没了）。四个时间都能经 `FOTELA_DEBUG_TUNING` 改，测试用。一个上传出问题只记一行，不挡别的。

### 30.7 谁能上传

每条路由照旧是 `table()` 里的一项，决定照旧只在 `auth::decide`。表多了一列"请求体是什么"（`json`、`file`、`empty`）：门卫以前对每个改东西的请求都查 `Content-Type` 是不是 JSON，现在只对收 JSON 的路由查；原有的路由都还是 `json`（`GET` 记作 `empty`），`POST /api/devices` 的 JSON 检查没松。`OPTIONS` 仍算改东西，所以别的网站的预检照旧 `403`；上传的预检是"给设备的"路由，没有 `Origin`、没有令牌的请求（苹果的）能过。没有一个回答带 `Access-Control-*`（有测试钉住）。

按 id 找上传时，门卫对谁都先找出它的库和建它的账号：别的账号、管理员也一样，一律 `404`；没有账号时（或 `--no-login` 没有会话）建的上传没有主人，只有同样没有账号的请求能接着传。

`serve` 写的东西：第三项改成"从监视目录**和上传**导入，经写入线程和同一条导入管线；上传的请求体收进库的暂存目录（`u-` 文件），直到导入"。

### 30.8 经过代理（2026-11-29，手动）

真的 `fotela serve`（debug 构建），Caddy 2.11.9，nginx 1.31.10，curl 8.7.1，macOS，草稿目录里的一个临时数据目录：

| | Caddy（HTTP） | Caddy（HTTPS，对客户端 HTTP/2） | nginx |
|---|---|---|---|
| 预检 | 200 加 `Upload-Limit`；别的网站的 403 | 同左 | 同左 |
| 说续传协议的上传 | `104`（原因短语被改成 "status code 104"）带代理自己的地址，然后 `201 imported`，2 KiB 和 50 MiB 都是 | 同左 | 转发了 `104`，把它当成最后的回答（访问日志记 104），再等 60 秒超时，客户端 "Empty reply from server"；服务端其实导入了 |
| 普通上传（不说协议） | `201` | `201` | 改过之后 `201 imported` |
| 截在 60%、`HEAD`、`PATCH` | — | `HEAD` 答 1450、`PATCH` 后 `200 imported` | — |
| 已有的 50 MiB、声明哈希、不带 `Expect` | — | 三次都是 `200 duplicate`，没有 `104` | — |

nginx 加不加 `early_hints` 都一样。

后来用一个几行的 Python 上游单独又量了一遍（nginx 1.31.10，原始套接字和 curl）。nginx **自己**发什么状态码都行（`return 418`、`return 299` 原样到客户端）；问题只在**转发上游的 1xx**：除了开了 `early_hints` 的 `103`（照中间回答转发，后面跟真正的回答；不开就丢掉），别的 1xx（`104`，连 `100 Continue` 也一样）都被当成最后的回答，后面上游真正的回答被当成它的正文。客户端看到的结果看情况：

| 情况 | 客户端拿到的 |
|---|---|
| 上游回答完就关连接 | `104`，再是当正文转过来的 `201` 字节，碰巧能用 |
| 上游保持连接（`serve` 就是），HTTP/1.1，缓冲开着（默认） | 只有 `104`；上游超时后连接关掉，`201` 丢了（错误日志 `upstream timed out ... while reading upstream`） |
| 同上，`proxy_buffering off` | `104` 和 `201` 字节都到，客户端解析得出来；但 nginx 认为正文没完，连接占到超时 |
| 对客户端 HTTP/2，缓冲开着 | `HTTP/2 104`，然后流被重置 `INTERNAL_ERROR` |
| 对客户端 HTTP/2，`proxy_buffering off` | `HTTP/2 104`，然后流被重置 `PROTOCOL_ERROR` |

手机经 HTTPS 连 nginx 基本是 HTTP/2，怎么配都不行。所以：**手机备份请用 Caddy（或 Traefik，也是 Go 写的，应同样转发；没试过）**。nginx 后面普通客户端能用，但苹果的后台上传说续传协议，拿不到最后的回答，会一直重试。

### 30.9 验证

- 测试：store 12 个、core 9 个（导入上传）加 10 个（清扫）、`interim.rs` 8 个、`upload.rs` 单元测试 10 个、`tests/upload.rs` 19 个（真的二进制、真的套接字）、`tests/crash.rs` 5 个（`upload.recorded`、`upload.completed`、`import.committed_one`，一张 Live Photo 两半都提交之后，后三个各带"索引也删掉"一遍），`tests/accounts.rs` 把每条路由按每种人走一遍时认识了 `{id}`，另有两个关于 JSON 路由和跨站的新测试。
- `equivalence` 长跑（release，`--ignored`）通过，1028 秒（导入改了第一步）。
- 用户在网页上看过真的验收库里配对后的 Live Photo（另一回事，同一天）。

### 30.10 没做的、没验证的

- **没在真的 iPhone 上试过。** 苹果发的协议版本、认不认一个裸数字的 `Upload-Limit`（草案里是 `max-size=`）、`BackgroundUploadURLBase` 要不要和真的地址一样，都要 iOS 试做去量（计划 5.2）。
- **nginx 后面苹果的后台上传不行**（30.8）。可以加一个关掉续传的开关（预检答 `501`、不发 `104`），给只能用 nginx 的人；用户 2026-11-29 定：先只用 Caddy，不加。要等 iOS 试做量出苹果在预检答 `501` 时会不会改用普通上传。
- 接受的风险（都要一个有写权限的账号）：很多个没收完的上传能把盘占满到剩余空间；慢慢地发能占住 8 个位置（没有空闲超时）。
- `fotela push`、加密模式下的上传暂存、网页的上传界面：不在这个变更里。
- Windows 上不查剩余空间（写满时写入失败）；Windows 和 Linux 上这些代码只会在 CI 里跑。
- 剩余空间不够的 `507` 没有测试（要真的把盘写满）；导入失败时回答里隐去细节的那条没有测试。
- "已经有了"的请求体是在处理函数里读完丢掉的，不占 8 个位置之一（只有写者能用，每个也受 `Content-Length` 限制）。

## 31. 给不随服务端发布的客户端的接口（2026-11-30）

OpenSpec 变更 `app-interface`（D1 到 D12 是定下来的做法和理由，还有安全审查）。只有服务端；这个变更没有动网页（网页后来换成了第 32 节的，它用这里的路由）。

### 31.1 为什么不是日志的位置

要回答"上次之后变了什么"，日志不够：导入只写 sidecar、不写日志记录，上传、监视目录、扫描进来的照片都不会出现；旧的客户端也看不懂以后新加的操作。所以给的是**状态**："这个资产（相册）现在是这样"或"没有了"。

### 31.2 盖戳

每个库一个计数器。`put_sidecar` 和 `apply_record` 每碰一个资产或相册，就在同一个事务里给它盖上下一个数。别的地方都不盖。`crates/fotela-index/src/feed.rs`，三张表，都不在规范转储里（重建盖戳的先后与在线时不同）：

- `feed_head (library_id, rev)`：这个库最后一个戳。按库分开，免得位置泄露没授权的库有没有动静。
- `feed_change (library_id, kind, id, rev)`：每个资产（0）、相册（1）最近一次的戳；东西没了这一行还在，"没有了"靠它说。
- `feed_open (n, library_id, open_id, first_rev)`：每次独占打开，每个库一行，`open_id` 是随机的 ULID，各库各一个（不从 `Env.ids` 来），`first_rev` 是这次打开的第一个戳。

存根盖在被并入的 id 上；操作按别名盖在保留的资产上；删相册时先盖相册里的资产（它们不再属于它，级联删除不会说）。没有效果的操作（不存在的相册、重复建的相册、已经不在的资产）不盖；同一个值再设一遍会盖。因资产 id 重复被拒的 sidecar 不盖。

### 31.3 一个位置还能不能接着用

位置里有 `open_id` 和戳。能接着用的条件：这个索引认得这次打开，并且戳不超过这次打开在这个索引里到过的地方（下一次打开的 `first_rev` − 1；最新的一次是 `feed_head`）。所以：

- 重启不影响位置（索引纪元每次打开都换，不能拿来当位置）；
- 重建出来的是新文件，旧的 `open_id` 都不认得；合并要重建，一样；
- 索引文件换回一份旧的拷贝、或者最后几个事务丢了，那之后给出的位置不会被错认：要么不认得那次打开，要么戳超出了范围。

`feed_open` 那一行在恢复重读 sidecar、补日志之前写（`Instance::open_feeds`），重建完也写一次，建库时给新库写一行。只读打开不写。

**代价**：`SCHEMA_VERSION` 4 → 5，现有的索引第一次打开时重建，`external_seen`、`watch_seen` 随之清空（外部库的下一次 `scan` 把每个文件再哈希一遍）。导入中途崩溃，下次启动重读所有 sidecar，整个库都会盖一遍新戳，客户端多读一遍，不会错。重建变慢（同一台 Mac、release，各量一次）：10 万资产加 10 万条记录 17.2 → 19.6 秒，加 100 万条 29.3 → 38.9 秒，仍在 8.2 的一分钟之内。

### 31.4 读出来

`Viewer::asset`（`fotela-core/src/detail.rs`）给出一个资产的全部：时间线条目的每个字段，名字和意思都一样（`id`、`captured`、`mime`、`duration_ms`、`name`、`live_video`、`thumb`、`version`），另有 `captured_offset_min`、`sort_ts`、`imported_at`、`width`、`height`、`orientation`、`gps`、`camera_make`、`camera_model`、`title`、`description`、`favorite`、`trashed_at`、`tags`、`albums`（相册 id）、`files`（`role`、`mime`、`size`、`content_hash`、`name`）。不知道的字段不出现，不写 `null`；从不给定位符和 sidecar 的键。回收站里的照样给，带 `trashed_at`。合并掉的 id 给出保留的那个。没有主文件的资产（内容属于另一个资产）当作没有。镜头、曝光这些没有记，所以没有。

`Viewer::changes`（`changes.rs`）给出一页：`changes`、`more` 和接着问的位置（JSON 里叫 `next`）。每一项是 `{"kind": "asset"|"album", "id", "asset"|"album": …}` 或者 `{"kind", "id", "gone": true}`；资产就是上面那个形状，相册是 `id` 和 `title`。不给位置就从头列，跳过没有了的，列完的位置接着问就是之后的变化，中间没有缝。一页最多 500 项。**一次回答里的所有东西来自一个读事务**：写入线程同时在另一个连接上提交，不这样就会漏。

位置是 `<open_id>.<戳>.<view>`，客户端不解析。`view` 是 `feed_view()`：`THUMB_VERSION` 加三个解码器（HEIC、RAW、视频）在不在，`serve` 启动时算一次。`thumb` 和 `version` 随它们变，而那时没有人盖戳，所以 `view` 不同的位置不能接着用。不放在索引里：只有 `serve` 会去试解码器。

验证：`fotela-core/tests/follow.rs` 随机地导入、操作、清除、合并、重启、丢索引，让一个客户端用随机的页大小跟着，同时和"不经过 feed 读全部"的结果比（资产表、相册表加 `Viewer::asset`）；另有一个写者不停地写、客户端在旁边跟的测试。去掉任何一处盖戳，前一个都会红；去掉那个读事务，后一个六次里红四次（2026-11-30）。

### 31.5 路由

| 路由 | 需要 | 由谁回答 |
|---|---|---|
| `GET /api/v1` | 无 | 新：支持的版本、一页的上限、功能；不说软件版本、库和账号 |
| `GET /api/v1/session` | 无 | 新：谁在问（会话或令牌）；没人登录就没有 `account` |
| `POST`、`DELETE /api/v1/session` | 无、会话 | 与 `/api/session` 同一个处理函数 |
| `POST /api/v1/devices` | 无（网页或设备） | 同 `/api/devices` |
| `GET /api/v1/devices` | 会话 | 新：没用过的设备没有 `last_used` |
| `DELETE /api/v1/devices/{device_id}` | 会话 | 同 `/api/devices/{device_id}` |
| `GET /api/v1/libraries` | 会话 | 新：`{"libraries": […]}`，每个库有 `library_id`、`slug`、`name`、`level`（`reader`、`writer`、`owner`）、`uploads`（上传收不收；外部库不管什么级别都不收）、`dated`、`undated` |
| `GET /api/v1/libraries/{slug}/timeline` | 读 | 新：条目与 `/api/timeline` 一样，多 `more` |
| `POST /api/v1/libraries/{slug}/ops` | 写 | 同 `/api/libraries/{slug}/ops` |
| `GET /api/v1/assets/{asset_id}` | 读 | 新：31.4 的资产；没有是 404 |
| `GET /api/v1/libraries/{slug}/changes?after=&limit=` | 读 | 新：31.4 的一页；`limit` 默认 200。接不上是 410，正文有 `start_over: true`；不是位置是 400；没授权的库不管给什么位置都是 404 |

读的回答有自己的形状，不跟着现在的网页（用户 2026-11-30：没有兼容要顾，照最好的来；OpenSpec D13）。只改了以后靠加字段补不了的：**每个回答都是对象；不知道的不出现，从不写 `null`；分页一律 `more`（现在还有没有）和 `next`（当 `after` 传回去）**。改东西的路由两个地址同一个处理函数，谁能做什么不会走样。旧地址的回答一个字没动。错误码、成批的操作、时间线条目更多的字段以后可以加。

路由当时一共 42 条；第 32 节加了网页的地址、删了重复的旧地址，当时 39 条；第 33 节加了三条，现在 42 条。不带令牌也不带 `Origin` 就能改东西的仍然只有设备登录（当时两个地址，用户 2026-11-30 同意；现在只有 `POST /api/v1/devices`）和上传的预检。

**承诺**：这些路由、上传的路由（第 30 节），以及原地不动的 `/t/`、`/o/`。从第一个手机 App 发布、或者第一次部署不随服务端发布的网页起算，哪个早算哪个；在那之前形状还可以改。一个版本之内只加路由、字段、参数和变化的种类，不改已有的意思；客户端忽略不认识的字段和种类。服务端回答当前版本和上一个版本。与这里重复的旧地址（`/api/session`、`/api/libraries`、`/api/timeline`、`/api/libraries/<slug>/ops`、`/api/devices`）在新网页换上之后删了（用户 2026-11-30，第 32 节）；上面表里说"同 `/api/…`"的是当时的写法。管理账号、建第一个管理员、监视目录、时区不在承诺里。

`crates/fotela/tests/app_interface.rs` 的 `version_1_answers_have_exactly_these_fields` 逐字段钉住每个回答：删掉、改名、改类型都会红。

### 31.6 没做的、没验证的

- **没有手机 App 用过**。第一个真的客户端是第 32 节的网页：会话、设备、库、时间线、资产走这里的路由；`changes` 还没有人用。
- 读相册、标签、收藏、回收站、搜索的路由：在 `web-organise`、`trash-and-gc` 里。镜头和曝光没有记，要先动抽取器和 sidecar。
- 2 万张合成照片上，500 项的一页 16 毫秒，从头读完 0.7 秒（release，本机）。10 万张没量（`p1-scale-acceptance`）。
- Linux 和 Windows 上只在 CI 里跑过（PR #34，2026-11-30，四项都通过）。

## 32. 网页：静态单页应用（2026-11-30）

OpenSpec 变更 `web-app-foundation`（计划 D20）。`crates/fotela/src/web/` 那三个手写的文件没有了；新的网页在 `web/`，是 Vite + React + TanStack Router、Query 的静态单页应用，Tailwind 4。它做旧网页做的事，外观和布局照用户选的设计图。**还没有的东西不出现**（相册、收藏、标签、归档、回收站、搜索、上传），也没有灰掉的按钮。时间线仍然按月分组、方格、一页一页地载入：按天、两端对齐、虚拟化是 `web-virtualized-timeline`。

### 32.1 构建和嵌入

- 源码在 `web/`，产物在 `web/dist/page`，不提交。`web/dist/` 里提交了一个 `.gitignore`：cargo 要盯着一个存在的目录，盯着不存在的会每次都重新编译（试过）。
- `crates/fotela/build.rs`（逻辑在 `build/table.rs`）把产物写成一张"名字、类型、`include_bytes!`"的表，没有新依赖。只认 `index.html` 和 `assets/` 下的文件，别的文件、不认识的扩展名都是构建错误：没有地址的东西不嵌。
- **没有产物也能构建**：嵌一个小页面，说没有构建前端、怎么构建。没有 Node 的机器照样 `cargo build`、`cargo test`。`FOTELA_REQUIRE_WEB=1` 时没有产物就是构建错误，发布和 CI 都设它。`FOTELA_WEB_DIST` 指别的目录。
- **没有的网页不能冒充测过的**：`FOTELA_TEST_WEB=works` 时，嵌的是小页面就让 `tests/page.rs` 失败；不设时打印 NOT TESTED。
- 运行 fotela 只要可执行文件自己（走查里把它单独拷到空目录、`PATH` 清空后打开过）。

### 32.2 地址

- 网页自己的地址有八个：`/`、`/login`、`/more`、`/photos/{slug}`、`/photos/{slug}/{asset_id}`、`/no-date/{slug}`、`/no-date/{slug}/{asset_id}`、`/settings/{section}`。每个都是路由表里的一条，什么都不要，答的是**同一份文档，同样的字节**，不管谁问、说的库和照片在不在；`no-cache`。文档里没有库、账号、资产的名字。
- `GET /assets/{file}` 只从那张表里给，名字里有内容的哈希，`immutable`；没有的 404 `no-store`。
- 没有兜底：别的路径还是 404，`/api/…` 更是。`web/src/paths.json` 是这些地址（当时八个，第 33 节加了两个），浏览器里路由的测试和 Rust 的测试都拿它对。
- **内容安全策略一个字没改**：没有内联的脚本和样式，没有 `data:`（`assetsInlineLimit: 0`），没有网络字体。React 的 `style` 走 DOM，策略允许。

- **重复的旧地址删了**（用户 2026-11-30）：`/api/session`、`/api/libraries`、`/api/timeline`、`/api/libraries/{slug}/ops`、`/api/devices` 共九条，只留 `/api/v1` 下的；答 404。第 16、22、27、28 节里写的旧地址都按这个读。没有发布过用它们的客户端。再没有哪条路由在查询串里说是哪个库，门卫也不再从那里读（`Where` 剩 `Slug`、`Asset`、`Upload`）。路由表 39 条。

### 32.3 网页里

- `web/src/api/`：`shapes.ts` 是每个回答的形状，运行时的值，类型从它推出来；`client.ts` 发请求；`queries.ts` 是所有的查询和修改。能用 `/api/v1` 的都用；建第一个管理员、账号、时区、口令没有版本 1 的地址，用旧的。
- **401**（登录自己的除外）：会话改成"没有人"，别的查询清空。清的时候不能只把缓存删掉：正在看它的组件不会知道，会继续显示上一个人的照片。所以有人看着的查询是重置，没人看的才删。会话里换了一个人也一样。
- 重新得到焦点（`visibilitychange` 和窗口的 `focus`）就重读；**重读失败时留着原来的**，页面上方说连不上。时间线重读后自己保持位置（Safari 没有滚动锚定）；在最顶上时不动，新照片就出现在那里。
- 网络请求不看浏览器说的"离线"（`networkMode: always`）：家里的服务器不需要因特网。
- **字符串**：`web/src/i18n/en/`，一块一个文件；`t()` 的键和占位都有类型。组件里写字符串过不了检查（`scripts/check-strings.mjs`，用 Vite 的解析器，TypeScript 7 没有能调的）。复数用 `Intl.PluralRules`，日期和数字用 `Intl`，目录的语言是 `en-GB`。服务端的错误句子是英文，原样显示并标成数据；网页自己说的只有连不上、429、登录不对、5xx。加一种语言是再加一份目录和一个选的办法，画面不用改；这个变更两样都没做。
- **假语言**（`vite build --mode pseudo`，只给走查用，不进可执行文件）：每个字符串长 40% 以上、带重音、加括号，日期是德语。
- 视频离开时先摘监听，再暂停、去掉 `src`、`load()`，与第 16 节一样。
- 查看器不管主题都是暗的，`.viewer-dark` 里用暗色的那一组值。
- **没有账号时**宽屏上由侧栏的"More"通到设置（时区、账号）；有账号时由右上角的圆钮。这一条是看截图才发现的：设计图里总有账号。

### 32.4 许可和供应链

- 进产物的包照 `deny.toml` 的单子（脚本直接读它），只在构建时用的另加 MPL-2.0、ISC、BSD-3-Clause、BlueOak-1.0.0、BSD-2-Clause、0BSD（后两样用户 2026-11-30 同意）。`npm run licences` 查锁文件里的每一项，还查版本写死、来自 npm、有哈希。
- 进产物的 19 项：18 个 MIT，1 个 Unlicense（`isbot`）。另有三个构建工具有自己的代码进了产物（Tailwind 的基础样式、Vite 的预载、Rolldown 的模块运行时，都是 MIT），也照进产物的单子查。许可文本由 `scripts/notices.mjs` 收成一个文件，嵌在可执行文件里，页面上有链接。
- `npm ci --ignore-scripts`：包的安装脚本从不运行。
- 没用 ESLint 和 jsdom：它们带来 CC-BY-4.0、Python-2.0，还把 TypeScript 压在 6。用的是 oxlint 和 happy-dom。

### 32.5 验证（2026-11-30，本机 macOS arm64）

- 组件和逻辑的测试（vitest，假的浏览器）245 个。
- **走查**（`web/walk/`，Node 直接跑 TypeScript，playwright-core，真的可执行文件、真的浏览器、生产构建、`examples/sample_photos.rs` 造的合成图库）：71 项都过。`contract`：`shapes.ts` 的每个形状对着真的回答，多一个少一个字段都不行。`viewer`、`login`、`accounts`、`zones`、`devices`、`app`：`viewer-page`、`accounts`、`time-zone`、`listen-and-device-tokens` 里说到网页的每个场景，和这个变更自己的。每一页都查：控制台没有错误、没有违反策略、没有请求去别处。`language`：21 个画面用假语言打开，每个字符串都在目录里。`layout`：21 个画面 × 两种语言 × 三种宽度（375、820、1440）× 明暗，共 252 种，查截断、重叠、对比度、只用键盘、触摸目标。走查一共找出网页的四处毛病，都改了。
- 浏览器是 Google Chrome，另用本机已有的无头 Chromium（`chromium_headless_shell-1243`，不是 CI 会下载的那一版）走过一遍，也都过；它在这台机器上放得了 H.264，所以"放不了 H.264"那一支只用造出来的坏文件走过。在只含会提交的文件的干净拷贝里把 CI 两个任务的命令排练过一遍。**Firefox 没有试过**；Safari 只在下面说的手机和模拟器上试过。
- **用户拿手机走了一遍**（任务 4.2，2026-11-30，iPhone 的 Safari，经 28.8 那条路）。报了四处，改完用户看过，都好了：
  - 页面要往右、往下拖才看得全。布局没有超宽：在模拟器的 Safari（iOS 27.2，402 px）里把每个画面量过，验收库也量过，没有一个元素出界。最可能的原因是 iOS 在字小于 16 px 的输入框上放大页面，登录之后不会缩回来；没有在模拟器里重现（WebDriver 的点按不触发放大）。输入框改成 16 px（`--text-input`），`touch-action: manipulation` 不让连点放大。走查的 `layout` 里加了一条，手机宽度下输入框的字小于 16 px 就不过。
  - GIF 只显示不动的第一帧。现在查看器里放 GIF 的原件；原件载不出来，或者系统设了减少动态效果，就显示缩略图。会动的 WebP 还是第一帧。
  - 关闭、详情、原件的图标小，难点：按的地方 48 px，图标 26 px，避开刘海和底部横条。
  - 没有明暗的开关：不加，跟着系统走（用户定）。
- 大视频另外量了一次（90 MB 的合成 H.264）：不按播放，3 秒里取了 1.2%；播放中翻走或关掉，请求马上结束，之后一个字节也没有。走查里的样片只有 1 KB，看不出这一点。
- 开发：`fotela serve --origin http://localhost:5173`，另一个终端 `npm run dev`。来源、主机名、cookie 的检查没有为它放松任何一处，用 `curl` 按代理会发的样子试过（换了端口的 cookie 照样收），没有在浏览器里长时间用过。

### 32.6 没做的、没验证的

- 手机横过来没有试过：侧栏可能在刘海下面。真机上每一步各自的结果没有逐条记，记的是用户报的毛病；iOS 的版本没有记。PR #35 在走之前就合入了。
- CI（PR #35，2026-11-30）：`web` 任务、macOS、Windows 第一次就过了，Linux 上无头 Chromium 起得来、也放得了 H.264。Linux 的字体比 macOS 的宽，走查因此又找出两处：顶栏的名字被按钮挤窄；账号表里只给读屏软件的表头跑到表的外面，把页面撑宽（把字距加宽在本机重现过，改了）。CI 没有 HEIC 解码器，那里走占位的一支，检查的名字里写着没测图。
- 十万张没有试：DOM 只增不减，重新得到焦点时把载入过的每一页都重读一遍。虚拟化是下一个变更。
- `@tanstack/react-virtual` 装了、还没有用，不在产物里。
- 网页上方断网的条在查看器打开时被挡住。

## 33. 回收站和清空（2026-11-30）

OpenSpec 变更 `trash-and-gc`（计划 3.16）。日志里早有 `asset.trash`、`asset.restore`、`asset.purge`，索引也认，但人只能用 `fotela debug op` 或手写的请求够到，没有地方看回收站，也没有东西清空它。

用户定的（2026-11-30）：`serve` 默认不自己清空，`--empty-trash` 才清；网页能放进、能看、能恢复，**不能永久删除**（以后另做，那时要打字确认，并要换掉"写接口不销毁任何东西"那条）；再加进来的内容会恢复；每次清空留一份审计文件；两边的设备同步删除是另一个变更 `delete-sync`。另外同意了三件：`serve` 多写一样东西、`SCHEMA_VERSION` 5 → 6、审计文件的样子。

### 33.1 命令

`fotela trash add <资产>... --library <库>`、`trash list`、`trash empty [--older-than 30d] [--apply]`、`fotela restore <资产>...`，都认 `--json`，actor 是 `cli`。放进和恢复各是一条操作，有一个 id 不认识就整个拒绝、什么都不记。`empty` 不加 `--apply` 只说会做什么；`--older-than` 是整天数，`0d` 是全部。有删不掉的文件时退出码 1。`trash list` 用写的方式打开：索引没有或旧的时候，只读打开列不出来。

### 33.2 清空

`fotela-core/src/trash.rs`。一次清空是一个 `Run`：`begin` 列出到期的并写审计文件；`step` 每次取 64 个，**在同一个写入任务里**重新查它们还在不在回收站、够不够久，再提交 `asset.purge`；`finish` 写结果。`serve` 里每一步是单独的写入任务，中间别的请求照常。检查不在 `validate_op`、`apply_record` 里：清除这个操作的意思没变。

审计文件 `meta/<库>/trash/<ULID>.json`（`fotela-protocol/src/trash.rs`，逐字节的 golden 测试）：`v`、`run_id`、`actor`、`older_than_s`、`started`、`planned`，结束时添 `outcome`（`finished`、`purged`、`kept`、`leftovers`）。删任何东西之前先写；写不了就什么都不删；写完的不再改；没有 `outcome` 的是半路死掉的。索引从不读它。没有要清的就不写。它是新的真相文件，格式从此只增不改。

`serve --empty-trash`：启动一分钟后一次，以后每天一次，只清 30 天以前的，actor 是 `trash`。时钟往前跳会提早清空，接受（又一个默认关着的理由）。三个时间能经 `FOTELA_DEBUG_TUNING` 改（`trash_empty_first_ms`、`trash_empty_every_ms`、`trash_retention_s`），测试用。

### 33.3 删不掉的文件

以前删原图失败是 `Err`：写入线程就此停下；下次启动重放到那条记录，再删、再失败，**整个数据目录打不开**（先重现了再改）。现在只容忍"这一个文件删不掉"这一种：记下来（`Leftover`），缩略图、别的文件、sidecar 照删。围栏关了、sidecar 删不掉，仍是 `Err`。

sidecar 为什么照删：留着的 sidecar 更危险。导入中断后的恢复重读所有 sidecar，却只从 `applied_seq + 1` 重放，被清除的资产会回到在线的索引里，和重建的不一样；同一内容再导入，会在那个键上看到旧 sidecar、沿用旧 id，以后重建时重放清除就把新导入的文件删了。留下的原图是内容已清除的孤儿：`verify` 会报，`repair --adopt-orphans` 不收。

下一次清空重试审计文件里记的那些，先确认：索引里没有哪一行是这个哈希或这个位置，文件的内容还是记下的那个。启动恢复和重建时删不掉的，也各写一份审计文件（actor `recovery`），所以也会重试。一次清空里遇到删不掉的文件、又半路被杀，那个文件哪里都没记：`verify` 找得到，没有东西重试它。

清除现在真的删缩略图（`DerivedStore::remove_derived`，这个哈希的所有种类和版本，只删本库、本机缓存里的）。正在做的缩略图：存完再看一眼那一行还在不在，不在就删掉。

### 33.4 路由和网页

- `GET /api/v1/libraries/{slug}/trash?after=&limit=`，读权限：时间线的条目加 `trashed_at`、`kept_until`，新放进的在前，`more`、`next`。
- `/t/<id>/<边长>?trash=1`，读权限，**只**答回收站里的资产，`private, no-cache`。不带它时照旧 404；`/o/` 一直 404。
- 库的列表多 `trashed`（几个）。放进和恢复用原来的写接口，它仍不收 `asset.purge`。
- 网页多两个地址 `/trash/{slug}`、`/trash/{slug}/{asset_id}`：能写的人在查看器里有"Move to trash"和"Undo"，回收站里有"Restore"；只读的人看得到、没有按钮。回收站里的视频只有一帧，不放。

路由 39 → 42 条。

### 33.5 再加进来的内容

以前库里有的内容一律算"已有"，在回收站里也一样，于是再加一遍的照片仍会到期被清掉。现在：

| 从哪来 | 怎样 |
|---|---|
| `fotela import` | 恢复，报告里数出来 |
| 上传（带不带哈希都一样） | 恢复，仍答 `duplicate` |
| 监视目录 | 只有**新见到的**文件恢复 |
| `fotela scan` | 从不恢复（外部库的文件一直在那里） |

恢复是这一批的索引事务之后的一条 `asset.restore`，只对当时真在回收站里的（不然白白给变化流盖戳）。之前死掉就还在回收站，再来一遍就恢复。

监视目录的"新见到"：索引里的 `watch_baseline` 记着一个目录被完整走过一遍，没有这一行就什么都不恢复（重建会清掉它，走到一半被杀也不会有）；有了之后，一个单元里的路径**全都**没见过才恢复，所以只是改了时间的旧文件、以前失败又重试的文件都不算。里面有列不出来的东西（读不了的子目录）的监视目录永远没有这一行。带删除开关的目录，内容还在回收站里的文件不删，列为跳过。

`has` 多一个 `trashed`：先问再传的客户端不会把人刚删的又传回来。

### 33.6 代价、没做的、没验证的

- `SCHEMA_VERSION` 5 → 6：现有的索引第一次打开时重建，外部库的下一次 `scan` 把每个文件再哈希一遍，变化流的位置答 410 一次，监视目录的第一遍什么都不恢复。
- 网页上永久删除、多选、按库定的期限、设备之间同步删除：都没做。备份那一边的延迟清理见第 34 节。
- 别的电脑的缓存（`FOTELA_CACHE`）里的缩略图不归这里删。
- 验证（2026-11-30，本机 macOS）：整套测试 1186 个通过，`equivalence` 长跑 1159 秒、`follow` 长跑 488 秒都通过，release 的冒烟测试、网页的 270 个测试、真浏览器的整个走查（走查里"还没有的画面"的单子去掉了 Trash）都通过。`equivalence` 在最后几处改动（路由之后的）之前跑的，那些没有动索引和日志。
- 用户没有拿真的库和手机用过。Linux、Windows 上只会在 CI 里跑；Windows 上正被读的原图删不掉，会成为留下的文件，这一条没有测过。
- "清空时别的请求有人答"：测试里数得到有应答，证明不了一定落在两批之间。
- 清空自己的毛病不让服务端停下：审计文件写不了或列不出来是 `Rejected`（什么都没删，第二天再试），结尾写不了只警告，记录里不合规矩的位置跳过；围栏关了、写日志失败照旧停下写入线程（审查时查出来并改的，有测试）。
- 留下的文件的位置后来又被同一内容的导入用上、而那次导入在改名之后、写 sidecar 之前被杀：重试会把它当留下的删掉。再导入一遍就回来了（`import` 的源文件还在；清除过的内容上传和监视目录都不收）。接受。

## 34. 备份（2026-12-01）

OpenSpec 变更 `backup-local-directory`（计划 D11、3.14、P6）。之前原图只有一份，没有做过恢复演练。

用户定的（2026-12-01）：用 restic，当独立程序随包带（不用自己复制目录树，不用 `rustic_core`）；`serve` 运行时也能备份，由管理员在网页上按按钮；文件夹在网页上设；外部库的原图默认不备份、可以选上；口令可有可无；留 30 天；没有记录的清除而不见了的，不丢；恢复时监视目录放到一边；restic 用官方发布的，里面一个 MPL-2.0 的模块可以接受（`docs/restic-licences.md`）。代价用户知道：备份里的照片用文件管理器打不开。

### 34.1 restic

`scripts/fetch-restic.sh <目录>` 取官方的 0.20.0（五个目标，按 SHA-256 钉住；签名没有核对），放成 `fotela-backup/`，带全部许可文字。只在 `FOTELA_BACKUP_TOOL_DIR` 或可执行文件旁边的 `fotela-backup/` 里找，从不看 `PATH`，报的版本不对就不用（`fotela-store/src/backup/restic.rs`）。环境清空后再起：用户的 `RESTIC_*`、`HOME` 到不了它；口令经环境变量给，不上命令行；`--no-cache`，只用本机的文件夹。`FOTELA_TEST_BACKUP=works` 让没有 restic 的测试失败，CI 三个平台都设了。

量出来的：文件清单一变 restic 就不认上一个快照、全部重读，所以每次都写明 `--parent`；`check` 的错误在标准错误里；恢复给回整条相对路径；杀掉之后的半截数据要 `prune` 才收走（34.5）。

### 34.2 一次备份

两个快照，带同一个备份 id 的标签（`fotela-protocol/src/backup.rs`，golden 测试，**格式从此只增不改**）：*files* 是 sidecar、sidecar 里写着的原图、封好的日志段，就地读；*cut* 是会原地改的：日志的当前段、`library.json`、清空的审计文件、`accounts.json`、`instance.json`、`config.toml`、`watch.json`，先抄到缓存里的私有文件夹。外部库选上时每个库再一个快照。**有了 cut 才算有这份备份**，它最后做。不备份的：`db/`、`derived/`、锁、暂存、没传完的上传、中断标记、`backup.json`。

次序（`set.rs`、`fotela-core/src/backup/push.rs`）：写入线程里抄 cut（快）→ 不加锁列 sidecar（这之后导入的也带上，没有坏处）→ 从 sidecar 列原图 → 推 files → 推 cut。备份期间不能清除，所以清空回收站和备份抢同一把锁，谁在跑另一个就等。

`backup.json`（数据根下，仓库 id、文件夹、口令、外部库的选择）只有主人能读，从不备份：恢复出来的拷贝不该往原来的备份里写。记着的仓库 id 对不上就什么都不写，所以没挂上的共享不会变成一份新备份。

### 34.3 完整不完整，什么能删

原图不会变，所以 restic 读了的每一个（新的、变了的）都再按 sidecar 的哈希核对一遍；不在的、大小不对的推之前就知道。因此**第一次备份每个原图读两遍**。上一份*完整*的备份有、现在没有的 sidecar、封好的日志段、整个库，没有清除记录能解释的，也算不见了（不查这一条，sidecar 丢了的照片会悄悄从备份里消失）。有任何一样，这份备份就是*不完整*的，照样做，退出码 1。治法：从备份里放回去，或 `fotela rebuild` 再 `fotela repair --adopt-orphans`（只再导入一遍不行，索引还认得它）；`backup push --accept-gone` 认下这次丢失。

`backup prune` 不加 `--apply` 只说会做什么，`serve` 从不删。能删的：比最新的一份早 30 天以上的。永远留最新的、最新的完整的；**最新的不完整时，最后一份完整的和它之后的都不删，一份完整的都没有时什么都不删**（审查时改的：原来只留最后一份完整的，那么它之后导入、之后丢失的照片会跟着不完整的备份一起被删）。快照的日期早于它的父快照（时钟往回走过）、时间读不出来、文件夹里有两个实例的备份：什么都不删。

### 34.4 命令、路由、网页

`fotela backup set|unset|push|status`（动数据目录，`serve` 运行时不行）；`backup list|verify|prune|restore --from <文件夹>`（只看备份文件夹，`serve` 运行时也行，不要 `FOTELA_DATA`）。`verify` 是 `restic check`，`--full` 读每一个字节。

`restore` 的次序：files 进目标 → 外部库的文件 → cut 进 `.restoring/` → 在里面把 `watch.json` 改名成 `watch.json.restored` → 逐个改名就位，`instance.json` 最后。所以半路停下的目标不是数据目录，恢复出来的也不会去碰监视目录。拷贝和原来的是同一个实例 id：`FOTELA_CACHE` 里已经有这个 id 的目录就拒绝（不然会用坏正在跑的那个的索引）；拷贝要给另一个 `FOTELA_CACHE`。外部库的文件只在给了 `--external-to` 时恢复，`library.json` 不改。restic 和 fotela 都不把恢复的文件刷到盘上，恢复完跑一遍 `verify --full`。

路由三条，都只给管理员（42 → 45）：`GET /api/backup`、`POST /api/backup/start`、`POST /api/backup/folder`。设文件夹要账号自己的口令（和登录共用限速），口令对了才去看文件夹；没有账号或 `--no-login` 时不能设。文件夹必须已经有、空的或是这个实例自己的备份，不能和数据目录、缓存、外部库、监视目录重叠。看文件夹不在写入线程上：挂死的共享会让服务端停写。网页在设置的"Backup"。重启之后只知道上一份完整不完整，不知道是哪些问题。

`serve` 因此多写两样：备份文件夹（数据目录之外，经 restic）和 `backup.json`。

### 34.5 验证和没做的

- 恢复演练（2026-12-01，本机 macOS arm64，验收库的克隆，918 个资产、7.5 GiB 原图）：第一次备份 23 秒，第二次 5 秒，`backup verify --full` 7 秒，`restore --full` 14 秒（`verify --full` 0 错 0 警告）；索引逐行相同，1839 个文件逐个 SHA-256 相同，真的验收库没有动。
- 10 万个合成资产（每个约 280 字节，release 构建，本机磁盘）：第一次 55 秒，没有新东西的一次 38 秒，多 100 个的一次 39 秒，恢复 48 秒，索引相同。`serve` 里备份 40 秒期间的 2431 次写：中位 4.2 毫秒，最慢 10 毫秒（没有备份时 4.0 和 31）。
- 12 GB 的第一次备份 15 秒时杀掉（已写 5.3 GB）：再跑一次全部重来，仓库 17.0 GB；`backup prune --apply` 收走没人用的数据（不管有没有备份要删）。长的备份不这样：restic 大约每 10 分钟存一次索引（限速 8 MB/s 量的：第一个索引文件在 10.1 分钟），11.1 分钟时杀掉、已写 5.3 GB，再跑一次只补 7.1 GB（共 12.0 GB），也就是最多重来十分钟左右。
- 没做的：自动备份和告警（`export-restore-and-scrub`）、S3 和 ssh（`backup-remote-backends`）、加密实例、事后改口令、网页上停下或恢复。
- Linux（arm64 容器，2026-12-01，以 root 运行）：备份的全部测试程序（protocol、store、core、`fotela` 的）和整个工作区的 clippy 通过；`fetch-restic.sh` 在那里也跑过。以 root 运行时"读不了的原图"那个测试打印 `NOT TESTED`。
- CI（PR #38）：macOS、Linux x86_64、Windows 上备份的全部测试都真的跑了 restic，都通过；网页走查在 Linux 上跑过。
- 没验证的：NFS（回环的也没有）、SMB、exFAT 的备份文件夹（SMB 上的仓库 restic 自己不建议）；真断电；1 TB；真的备份目标（用户只在验收库的克隆上看过网页）。Windows 上服务端被杀之后 restic 可能把手上那一部分写完，留下没有 cut 的部分（不算备份，`prune` 收走）。租约丢了或收到信号时先停 restic（最多等 3 秒）没有单独的测试。
- 已知的：清除过、又故意再导入、之后 sidecar 丢了的，会当作已清除，不报。一个封好的日志段被改坏了备份看不出来，`verify` 看得出来。

## 附录 A：加密模式的格式规范（P5 实现）

**本规范未经密码学专业审阅。** 实现之前至少要做两件事：与一个独立实现交叉验证测试向量；请懂行的人看一遍。

### A.1 密钥

沿用计划 3.8 的层次，这里只补派生细节。派生一律用 BLAKE3 的 `derive_key` 模式，上下文字符串固定：

| 派生出的密钥 | 输入密钥材料 | 上下文字符串 |
|---|---|---|
| 文件密钥 | 库 DEK ‖ 文件 salt | `fotela v1 file key` |
| blob 命名密钥 `K_name` | 库 DEK | `fotela v1 blob name` |
| 数据库密钥 | 系统密钥 SK | `fotela v1 index db` |
| 系统文件密钥 | SK ‖ 文件 salt | `fotela v1 system file key` |

`blob_id = BLAKE3 keyed_hash(K_name, 明文)` 的前 32 字节，十六进制。

### A.2 容器

```
偏移  长度  内容
0     6     魔数 "FOTELA"
6     1     格式版本 = 1
7     1     种类：1 原图，2 sidecar，3 派生物，4 系统文档，5 日志段
8     16    library_id（系统文档填零）
24    1     块大小的以 2 为底的对数 = 20（1 MiB）
25    16    文件 salt（随机）
41    7     nonce 前缀（随机）
48    16    保留，填零
64    …     密文块
```

- AEAD：ChaCha20-Poly1305。每块密文 = 明文块 + 16 字节标签。
- nonce（12 字节）= 7 字节前缀 ‖ 4 字节大端块序号 ‖ 1 字节末块标记（末块为 1，其余为 0）。这是通行的 STREAM 构造的布局；**实现时优先直接用 RustCrypto 现成的 STREAM 实现，其确切的 crate 名与布局细节待复核**，若有出入以现成实现为准并修订本表。
- 每一块的 AAD 都是完整的 64 字节文件头。
- 空文件也有一个末块（明文长度 0）。
- 范围读：第 *i* 块在偏移 `64 + i × (2^20 + 16)`。明文长度由文件大小推出。

能检出的篡改：块重排（序号不符）、截断（没有带末块标记的块）、跨文件换块（文件密钥不同）、改文件头（AAD 不符）。

### A.3 加密模式下的日志

容器整体封口后不能追加，所以当前段用记录格式：

```
段头（64 字节，同 A.2，种类 = 5）
重复：4 字节大端长度 ‖ 密文（明文记录 + 16 字节标签）
```

每条记录的 nonce = 7 字节前缀 ‖ 4 字节大端记录序号（段内，从 0 起）‖ 0。AAD = 段头。明文是 5.4 里的同一行 JSON。段封口后的校验方式与明文模式相同（下一段段头里记哈希，对密文算）。

### A.4 测试向量

随 P5 的实现一起产出，纳入仓库。P0 只交付本规范，不交付向量。用固定的 DEK、salt、前缀，覆盖这些明文长度：0、1、2^20 − 1、2^20、2^20 + 1、3 × 2^20。每个向量由 Rust 实现生成，再由一个独立的脚本实现（不同语言、不同库）解出并比对。

---
