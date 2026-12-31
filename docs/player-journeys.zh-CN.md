# OpenKart 终端玩家指南

第一次使用请先[安装 OpenKart](../tutorial/getting-started.zh-CN.md)。准备好自己有权使用的资源目录，打开它就应该能看到 `aaa.pk`。

| 我想做什么 | 运行命令 | 接下来 |
| --- | --- | --- |
| 跑第一场比赛 | `openkart play` | 输入资源路径，预检成功后选自由比赛，选“预检比赛设置”核对参数，再选“开始比赛” |
| 重跑上次自由比赛 | `openkart play` | 主菜单按小写 `l`，确认后从起点开跑 |
| 选课或考驾照 | `openkart lesson play` | 输入序号或[课程 ID](#驾校与驾照考试) |
| 选剧情关卡 | `openkart run --story play` | 选章后选关，按 `b` 返回 |
| 重玩上次剧情 | `openkart run --story resume` | 从[上次关卡的起点](#剧情选关与续玩)开始 |
| 和朋友联机 | `openkart play` | 主菜单按 `4`，再选[开房或加入](#局域网联机) |
| 找回进度 | `openkart progress` | 如果记录为空，先[核对资源包和档案](#找回进度) |

## 首次设置或更换资源目录

菜单里按回车只在本次使用该路径。想用上表中的独立命令，可以在首次预检成功后选择“保存并使用”。也可以按下表选择适用的命令，把示例路径换成自己的目录。

| 场景 | 命令 |
| --- | --- |
| 先检查目录，暂不保存 | `openkart run --dry-run --one-shot --client "/path/to/Data"` |
| 首次创建配置 | `openkart config init --client "/path/to/Data"` |
| 已有配置，改用新目录 | `openkart config set --client "/path/to/Data"` |
| 核对保存的路径 | `openkart config show` |

## 终端操作

在交互终端直接运行 `openkart`，也可显式运行 `openkart play` 或 `openkart play --client "/path/to/Data"`。如果设置了 `CI` 或重定向了标准输入、输出或错误流，直接运行 `openkart` 会显示帮助。输入路径时可粘贴带成对直引号或弯引号的路径。菜单编号支持全角数字。

| 操作 | 终端用法 |
| --- | --- |
| 查找内容 | 输入名称或编号搜索，用 ↑↓ 移动，回车选择。可用 Tab 切换筛选组，←→ 切换分类，Ctrl+R 重置。剧情关卡使用原始关卡编号。筛选后只接受匹配项，输入 `/` 才会恢复全部选项。赛道、赛车、角色使用 `list --search` 查询，可忽略名称中的空格 |
| 返回或退出 | Esc 先清空搜索，再按返回。Delete 直接离开列表。主菜单按 Esc 退出 |
| 自由比赛 | 选择设置项并回车编辑，Delete 撤销最近一次修改。选“开始比赛”后回车。菜单使用 `run --remember`，正常关窗后保存赛道、赛车、角色、速度档、圈数和所选装备 |
| 装备 | 在自由比赛中选择装备分类，按名称或编号搜索。选择“沿用默认”可取消该项临时选择。`s` 保存为默认只影响自由比赛，`p` 写入档案会将所选装备保存到当前 profile，供联机使用。 |
| 重玩 | 主菜单小写 `l` 调用 `progress --last-race --json` 取回上次选择，确认后从起点开跑。沿用当前档案和配置。按 `r` 重玩上次剧情 |
| 查进度 | `openkart progress` 查看记录。脚本可用 `openkart progress --json` 和 `openkart lesson --json` |
| 连续比赛 | 局域网按 1 快速开竞速赛，按 6 快速开道具赛，两者均为双人房且默认开启车车碰撞。确认地址、选赛道后自动坐 1 号位。房主和加入者各自使用当前 profile 的赛车、角色和装备，房间指定的字段优先。全员入场后打开比赛窗口。按 2 粘贴房间码加入。按 3 再来一局，使用新码。按 4 自定义开房，用规则文件的 `"contact": false` 关闭碰撞，按 5 用文件加入。房间码只私发给对应车手 |

预检前的“当前选择”列出手动选择和默认项。选择“预检比赛设置”后查看“实际比赛参数”，可以核对档案、配置和资源包共同决定的结果。只有昵称的档案可能仍需按 `2` 选车、`3` 选角色。

关闭比赛窗口后，终端回到启动这一局的菜单。驾校和剧情会刷新进度，保留页码和筛选条件。在剧情选关页按 `b` 可以回到原先浏览的章节页。自由比赛保留当前选项，局域网回到开房和加入菜单。退出整个 CLI 后清除浏览位置。直接指定关卡 ID 的命令仍只执行一次。

## 驾校与驾照考试

速度档 `--speed l3` 只影响行驶参数。要参加 P872 的 L3 计时考试，请用 `openkart lesson exam-25`。

`openkart lesson` 列出本包的课程、不可用项和首次通过用时。用 `openkart lesson play` 在终端输入左侧序号或完整课程 ID，选到不可用项可以重选，输入 `q` 退出。也可直接传课程 ID 启动，或者用 `--check` 先准备场景。预检不创建图形设备，也不验证所有贴图。驾照考试使用十六进制编号，驾校使用十进制编号。P872 默认车为 `practiceR4`，P3563 使用课程中玩家的 `kartId`，缺省或为零时读取 `practiceKart.kartName`（国服为 `practiceV1`），默认角色为 `dao`。可用 `--kart` 和 `--character` 指定准确 ID，优先于档案和配置中的默认值。

用 `openkart lesson tutorial` 或在选课菜单输入 `tutorial` 可连续学习国服 P3563 第 1、2 课。两课分别开窗，沿用同一档案和显式指定的赛车、角色。只有本次通过才会继续，失败后可重试或退出。关闭窗口结束连续教学。预检会显示选定的车辆。

```sh
openkart lesson tutorial --check
openkart lesson play --check
openkart lesson --client "/path/to/P872/Data" exam-25 --check
openkart lesson --client "/path/to/P3563/Data" school-1
```

P3563 驾校中按 Esc 暂停或继续。结算动画结束后，按 Enter 重试，按 Esc 退出。

## 剧情选关与续玩

故事选关可按 `b` 返回选章，按 `q` 退出。在选章时按 `r` 重玩上次关卡。续玩从该关起点开始。正常关闭窗口会更新上次进入的关卡，只有实际通过才记为已通过。无窗口模拟、截图、外部控制或 `--records off` 不更新故事记录。

想先看关卡条件，可以运行 `openkart run --story list`，再将返回的 `querySelector` 传给 `--story`。标为 `requires_multiplayer` 的关卡无法单人启动。要开跑，使用关卡难度对应的 `launchSelector`。详见[剧情查询和启动示例](gameplay/story.md)。

剧情存档读取失败时，先备份错误中指出的文件。使用提示中的 `openkart run --story play --records off` 命令可以临时选关。期间不读写剧情进度，旧文件会保留。

## 局域网联机

双方使用相同版本和相同的 P3563 资源包，在可信局域网内操作。房主把同版本的 `direct-server` 放在 `openkart` 旁边。两人都运行 `openkart play`，按 `4`。

1. 房主按 `1`，确认局域网地址并选赛道。只把以 `OK1-` 开头的完整房间码私发给朋友。
2. 朋友按 `2`，粘贴房间码。跨电脑连接时检查房主地址，`127.0.0.1` 只适用于同一台电脑。房间码和比赛分别使用同一端口的 TCP 和 UDP。
3. 回到局域网菜单后按 `3` 可重复上次操作。下一局使用新码。

自定义开房时选连续局数，或运行 `direct-server --room-codes --rounds N …`。每局按车位私发新房间码，车手在局域网菜单按 2 粘贴。详见[准备状态与连续比赛](../crates/direct/README.zh-CN.md#准备状态与连续比赛)。

## 找回进度

本地进度位于 `~/.openkart/progress/` 下，按资源包索引内容和车手档案路径分开。未选档案时使用配置文件路径区分玩家。更换档案路径或资源包索引后会看到另一份进度。课程继续使用原来的授级规则，P2626 仅支持局内结果。

先用 `openkart config path` 核对配置文件位置，再用 `openkart config show` 核对资源路径和默认档案。保留原来的进度文件，按开局时的方式查询。

| 开局方式 | 查询命令 |
| --- | --- |
| 指定车手档案 | `openkart progress --profile "player.json"`，换成原档案路径 |
| 忽略车手档案 | `openkart progress --no-profile` |
| 只查剧情记录 | `openkart progress --story-only --json` |
| 查上次记住的自由比赛设置 | `openkart progress --last-race --json` |

## 复制命令和编写脚本

菜单只负责选项和命令。每次调用前先在标准错误打印实际命令，再把同一组参数直接交给程序。查询和预检可以在相同目录、相同环境重跑。创建配置时已有文件会受到保护。菜单每次开房自动生成新目录。复制单房间命令时，可删掉最后的目录参数或改成新路径。Windows 用 PowerShell，其他平台用 POSIX shell。资源列表、进度和预检的结构化输出由菜单读取。自动化脚本可直接调用这些命令。

赛道优先按客户端选图窗口的主题顺序排列，主题内依次参考本区赛道表和通用赛道表。赛车、角色和装备优先按本区图鉴顺序展示，图鉴没收录的按物品表顺序补在后面。多个物品共用一个车型时，车型只在最早匹配的位置出现一次。菜单与同资源包、同区服的 `api catalog list` 使用相同排序。更新后旧编号可能变化。筛选时保留原列表编号，自动化脚本请使用资源 ID。参见[用 Python 从资源查询跑到比赛模拟](integration/public-api.zh-CN.md#用-python-从资源查询跑到比赛模拟)。
