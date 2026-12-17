# 当期爬塔维护说明

本文记录当前当期爬塔的运行入口、执行顺序和素材用途，供新一期活动更换页面或挑战流程时参考。

## 当前功能范围

当前运行流程只执行门票爬塔和体力爬塔。两种类型分别由 `enable_pass` 与 `enable_ap` 控制。只打开一种时只运行该种，同时打开时由 `run_order` 决定先后。开始每种模式前先判断当前是否已经在该模式的挑战页。已在挑战页时直接挑战，位于活动页时直接打开对应挑战入口，只有处于其他页面时才导航回活动入口。


## 执行入口与分工

桌面端在启用 `activities` native feature 时，把 `ActivityShikigami` 任务交给 Rust worker。Rust 控制状态顺序，Python bridge 复用现有的截图、模板与 OCR、页面导航、点击、通用战斗和奖励处理能力。

| 文件 | 职责 |
| --- | --- |
| [`bridge/native_tasks.py`](../bridge/native_tasks.py) | 将当期爬塔任务接入 native activity task。 |
| [`bridge/native_activities.py`](../bridge/native_activities.py) | 提供活动设置，执行页面导航、OCR、模板点击、资源检查、随机等待和战斗操作。 |
| [`src/task_worker/activities.rs`](../src/task_worker/activities.rs) | 保存本期运行类型、先后顺序、入口等待、循环、次数限制和退出流程。 |
| [`tasks/ActivityShikigami/config.py`](../tasks/ActivityShikigami/config.py) 与 [`tasks/Component/BaseActivity/config_activity.py`](../tasks/Component/BaseActivity/config_activity.py) | 保存开关、运行顺序、次数上限和共用的爬塔防检测开关。 |
| [`tasks/ActivityShikigami/page.py`](../tasks/ActivityShikigami/page.py) | 定义活动页、门票地图页以及它们和庭院之间的导航关系。 |
| [`tasks/ActivityShikigami/script_task.py`](../tasks/ActivityShikigami/script_task.py) | 保留原 Python 执行流程和测试入口。桌面端启用 native activity 时，实际任务控制流在 Rust worker，涉及流程变化时应同步核对这里的旧实现。 |

## 当前运行流程

1. Python bridge 根据 `general_climb.run_sequence_v` 生成启用类型，并将类型索引和次数上限传给 Rust。页面导航接受当前模式的挑战页作为有效目标，避免从挑战页回退庭院。
2. Rust 按配置顺序运行每个类型。每种开始前导航至当期爬塔活动页，并设置当前模式索引。
3. 门票模式点击黄色返回按钮进入牌中幻境地图。若当前没有挑战按钮，循环会检查门票数量，并在地图页点击探索区域推进流程。
4. 体力模式点击体力爬塔入口。bridge 最多等待 60 秒，以“挑战”OCR 识别挑战页，同时按 1 秒间隔尝试点击入口。超时会记录警告并结束当前类型。
5. 两种模式在挑战循环中处理通用确认框、忽略提示和奖励。每秒最多检查一次“挑战”OCR。门票模式先确认门票标志与剩余票数。
6. 找到挑战按钮后，Rust 锁定当前阵容，检查对应素材数量，并按需随机等待，再由通用战斗引擎开始战斗。是否执行防检测随机动作由“通用爬塔”里的单一开关控制，两种模式共用该值。
7. 战斗完成后继续检查挑战页面和剩余次数，直到达到次数上限或素材耗尽。之后退回活动主页面，再运行顺序中的下一种类型。
8. 所有启用类型结束后返回庭院并完成任务调度。

### 模式与资源对应关系

| 模式 | 页面识别 | 可挑战条件 | 素材数量 |
| --- | --- | --- | --- |
| `积分门票` (`pass`) | `O_FIRE` 识别挑战文字，`I_SCORE_TICKET` 识别灰色卷轴 | 标志存在，`O_REMAIN_SCORE_TICKET` 大于 0 | `O_REMAIN_SCORE_TICKET` |
| `体力门票` (`ap`) | `O_FIRE` 识别挑战文字，`I_STAMINA_TICKET` 识别顶部左侧蓝色卷轴 | `O_REMAIN_STAMINA_TICKET` 大于 0；图标匹配失败时仍读取数量 OCR | `O_REMAIN_STAMINA_TICKET`，读取蓝色卷轴右侧数量 |

两个模式共享挑战文字 OCR、防检测开关和战斗循环。素材模式标志和右上角数量 OCR 用于确认当前资源类型和剩余数量。

爬塔任务不再提供单独的“通用战斗”配置组。通用战斗引擎仍负责执行战斗，但使用当前阵容、锁定阵容，不配置爬塔专属的预设阵容和绿色标记。

## 素材目录分类

| 目录或文件 | 内容与用途 |
| --- | --- |
| [`tasks/ActivityShikigami/as/`](../tasks/ActivityShikigami/as/) | 当期活动入口、体力挑战入口、模式标志、队伍锁定图标和门票地图标题模板。PNG 是模板图，`image.json` 保存模板名、搜索区域、匹配方式与阈值，`pages.json` 描述入口页导航素材，`click.json` 保存区域点击规则。 |
| [`tasks/ActivityShikigami/fire/`](../tasks/ActivityShikigami/fire/) | 挑战页 OCR 和资源数量 OCR。`ocr.json` 保存“挑战”、体力门票和积分门票数量的 OCR 区域及规则。目前该目录的 `image.json` 和 `click.json` 为空。 |
| [`tasks/ActivityShikigami/assets.py`](../tasks/ActivityShikigami/assets.py) | Python 运行时使用的规则对象，包括模板路径、ROI、OCR 关键词和点击区域。文件头标明由素材抽取工具生成，调整 JSON 或模板后要重新生成并检查对应规则。 |
| `tasks/GlobalGame/`、`tasks/GameUi/` 与 `tasks/Component/` | 通用确认、返回、奖励、忽略提示、活动导航和战斗素材。优先复用这些已有规则，活动目录只保留本期专属素材。 |

### 当前活动专属规则

| 规则名 | 素材位置 | 当前用途 |
| --- | --- | --- |
| `I_SHI` | `as/as_shi.png` | 从庭院进入活动。 |
| `I_BOSS_CLIMB_ENTRY` | `as/as_boss_climb_entry.png` | 当期活动页「偿还之夜／首领」入口模板，作为 Boss 爬塔入口识别素材。 |
| `I_TO_BATTLE_MAIN` | `as/as_to_battle_main.png` | 活动页内的体力爬塔挑战入口，也作为返回活动主页面的识别标志。 |
| `I_SCORE_TICKET` | `as/as_score_ticket.png` | 识别本轮积分门票的灰色卷轴图标。 |
| `I_STAMINA_TICKET` | `as/as_stamina_ticket.png` | 识别顶部左侧本轮体力门票的蓝色卷轴图标，搜索区域位于 x=690 至 865。 |
| `I_PASS_MAP` | `as/as_pass_map.png` | 确认已进入门票地图。 |
| `I_LOCK`、`I_UNLOCK` | `as/as_lock.png`、`as/as_unlock.png` | 根据该模式的预设阵容配置调整挑战页队伍锁定状态。 |
| `C_PASS_MAP_NODE` | `assets.py` 中的区域规则 | 在门票地图探索区域点击以推进至挑战。它是大区域点击规则，不是某一个固定节点模板。 |
| `O_FIRE` | `fire/ocr.json` | 识别并点击挑战文字，也用于判断挑战页是否已显示。当前流程不使用单独的挑战按钮图像模板。 |
| `O_REMAIN_STAMINA_TICKET` | `fire/ocr.json` | 读取顶部左侧蓝色卷轴右侧的体力门票数量。 |
| `O_REMAIN_SCORE_TICKET` | `fire/ocr.json` | 读取灰色卷轴右侧的积分门票数量。 |

`ROI` 坐标按照当前游戏窗口素材配置，修改截屏分辨率、窗口缩放或界面布局后，需要重新标定前景区域和搜索区域。模板的前景区域用于从截图裁出模板，搜索区域限制运行时匹配范围。

## 新一期更新清单

1. 获取活动入口、门票地图、各挑战页面和战斗准备页面的实际窗口截图。记录每个页面之间的点击顺序及返回方式。
2. 将新页面模板和 OCR 区域归入 `as/` 或 `fire/`。每类规则更新其 JSON 定义和模板文件，再重新生成 `assets.py`。
3. 更新 `page.py` 的页面锚点及导航连接。若入口步骤变化，也更新 Rust 对应流程和 `bridge/native_activities.py` 中的动作。
4. 更新对应模式的页面识别、入口点击、挑战判断、资源数量检查和耗尽后的退出条件。确认新模式与现有模式分别启用时，只会检查本模式需要的素材和流程。
5. 若增加 Boss 或 100 体类型，扩展 `GeneralClimb.run_sequence_v`、Rust `Mode`、模式设置传递和 bridge 执行动作，并补齐页面素材、资源检查、阵容处理与完成条件。配置里已有字段并不代表运行逻辑已经支持。
6. 检查 `script_task.py` 中保留的 Python 流程与 `script_test.py`，避免测试入口继续引用已删除的素材或旧页面。
7. 更新素材后核对模板名称和文件名一致，校验 JSON 和 Python 语法，再按页面逐步验证入口、挑战点击、资源耗尽、战斗结算、回退和两模式顺序。

## 维护注意点

- 活动专属模板的规则名需要同时与 `assets.py` 属性名、JSON `itemName` 和 PNG 文件名匹配。
- 当前 native bridge 在生成运行列表时会跳过次数上限为 `None` 的模式，Rust 会跳过次数上限为 0 的模式。要运行对应模式，需保持开关启用并设置正数次数上限。
- 门票和体力模式共用 `general_climb.enable_anti_detect`。增加新挑战类型时沿用这一开关，避免为相同的防检测功能增加重复选项。
- 旧配置中的 `run_sequence` 会迁移为各模式开关和门票、体力顺序。调整配置字段时要保留这段兼容逻辑，或明确处理既有用户配置。
- 改变 OCR 挑战文字或区域时，要一起核对页面等待、挑战点击、资源检查和战斗结束后的页面识别，因为它们共用 `O_FIRE`。
- 门票地图推进目前通过大区域点击完成。若新一期地图节点位置或交互方式不同，需要重新检查 `C_PASS_MAP_NODE` 的区域和页面推进条件。
- `script_task.py` 是旧 Python 路径，Rust worker 是桌面 native 路径。改动流程时要确认目标入口使用哪条实现，并避免只改其中一条后造成行为差异。




## 偿还之夜 Boss 爬塔

Boss 爬塔由 `enable_boss` 单独控制，默认关闭，次数上限使用 `boss_limit`，默认 50 次。门票和体力模式仍按原有顺序执行，Boss 排在两种模式之后。运行时用「偿还之夜」标题识别 Boss 页，用挑战按钮模板识别开始挑战。挑战前读取右上角账号体力，体力低于单次消耗的 12 点时停止。

Boss 胜利结算用胜利图案模板识别。模板避开下方「本次伤害」数值，不对伤害进行 OCR。每次挑战前会读取每日进度，识别到 200/200 时停止。
