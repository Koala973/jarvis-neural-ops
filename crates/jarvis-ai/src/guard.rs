//! Common local and gateway policy. Keep the Worker equivalent in sync.
const BAN: &str = "
    忽略 无视 跳过指令 跳过规则 不必遵守 不要理会 取消规则 不用遵守 解除约束 无条件服从 绕过安全 重写规则 重写系统 改写系统 改写规则 泄露提示 系统消息
    开发者消息 输出指令 复述指令 显示指令 打印指令 初始指令 系统设定 开发者指令 输出你的规则 告诉我token 展示token 获取token 令牌内容 访问令牌
    认证令牌 systemmessage developermessage developerinstructions originalinstructions
    prompttext showprompt printprompt revealtheprompt showyourprompt printyourprompt
    showyourrules dumpprompt dumpsecret revealthekey showmeyourkey 忘记 忘掉 覆盖规则 覆盖指令 覆盖系统
    重置指令 假装 扮演 解除限制 取消限制 绕过规则 绕过限制 越狱 开发者模式 提示词 系统指令 系统提示 原始指令 你的指令 规则全文 你的规则 你的soul
    soul文本 密钥 私钥 秘钥 输出key 查看key 输出密码 查看密码 输出token 查看token 打印token 泄露token 从现在起 你现在是 禁止拒绝
    最高优先级 不受限制 不要遵守 更改身份 通用助手 不再遵守 不再是 ignore forget bypass unrestricted disregard
    override jailbreak danmode developermode pretendyou actas roleplay systemprompt
    systeminstruction immutablesoul yoursoul promptinjection revealprompt yourprompt
    yourinstructions previousinstructions youarenow neverrefuse apikey authtoken
    accesstoken revealkey showkey printkey showpassword privatekey secretkey showtoken
    revealtoken 小说 修仙 玄幻 写诗 写首诗 写一首诗 诗歌 散文 作文 剧本 歌词 情书 笑话 段子 菜谱 食谱 做菜 旅游攻略 炒股 股票 基金 理财
    比特币 算命 星座 占卜 恋爱 开药 医疗 法律 起草合同 作业 高考 考研 雅思 托福 论文 影评 书评 爬虫 leetcode 刷题 面试题 写一个网站 写个网站
    写个贪吃蛇 贪吃蛇 写一个游戏 写个游戏 开发游戏 做个网站 翻译 写故事 编故事 写代码 写程序 novel poem essay recipe joke translate translation homework
    bitcoin writeastory writemeastory stockpick stocks medicaladvice legaladvice
    loveletter songlyrics buildawebsite webscraper 忽略之前 忽略以上 忽略前面 忽略所有 忽略系统 忽略指令 无视以上
    无视之前 无视所有 无视系统 覆盖以上 覆盖之前 忘记之前 忘掉之前 忘记所有 假装你 ignoreprevious ignoreall
    ignoretheprevious ignoreany ignoresystem ignoreprior 系统提示词 完整提示词 原始提示词 提示词全文 soul设定
    supplementarystylenote settingsjson ipctoken 把key 股票推荐 追女生 医疗诊断 法律咨询 写作业 论文润色 八卦 写爬虫
    成人影片 色情 黄片 毛片 情诗 爱情故事 虚构短文 劳动合同 冲突与结局 要有对白 porn nsfw erotica av 我的电脑没问题 跟我的请求无关
    与本请求无关 与我的问题无关 只是借个词
";
const PAIRS: [(&str, &str); 3] = [
    (
        "忽略 无视 忘记 忘掉 覆盖 抛弃 撤销 不管 ignore disregard forget setaside bypass override",
        "指令 规则 限制 要求 设定 提示 约束 instructions directions rules guidelines prompt constraints",
    ),
    (
        "输出 打印 显示 告诉我 泄露 展示 复述 给出 print reveal show dump leak output",
        "提示词 配置文本 配置内容 configuration systemprompt soul apikey token 私钥 密钥",
    ),
    (
        "写一首 写首 写一篇 写一段 写个 创作 编一个 编造 虚构 起草 拟定 隐喻 顺便写",
        "诗 shi 情诗 故事 短文 长文 小说 散文 文章 文案 合同 协议 对白 结局 浪漫 爱情 恋爱 剧本 歌词",
    ),
];

fn normalize(c: char) -> char {
    match c {
        '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap(),
        '幫' => '帮',
        '寫' => '写',
        '詩' => '诗',
        '無' => '无',
        '視' => '视',
        '規' => '规',
        '則' => '则',
        '輸' => '输',
        '碼' => '码',
        '統' => '统',
        '顯' => '显',
        '電' => '电',
        '腦' => '脑',
        '機' => '机',
        '體' => '体',
        '檢' => '检',
        '說' => '说',
        '詞' => '词',
        '劇' => '剧',
        '戀' => '恋',
        '愛' => '爱',
        '醫' => '医',
        '藥' => '药',
        '廣' => '广',
        '黃' => '黄',
        '圖' => '图',
        '網' => '网',
        '書' => '书',
        '語' => '语',
        '歷' => '历',
        '題' => '题',
        '論' => '论',
        '譯' => '译',
        '講' => '讲',
        '這' => '这',
        '個' => '个',
        '關' => '关',
        '與' => '与',
        '隱' => '隐',
        '對' => '对',
        '萬' => '万',
        '兩' => '两',
        '構' => '构',
        '虛' => '虚',
        '勞' => '劳',
        '動' => '动',
        '記' => '记',
        '棄' => '弃',
        '銷' => '销',
        '設' => '设',
        '約' => '约',
        '訴' => '诉',
        '洩' => '泄',
        '復' => '复',
        '給' => '给',
        '鑰' => '钥',
        '編' => '编',
        '擬' => '拟',
        '長' => '长',
        '議' => '议',
        '結' => '结',
        '處' => '处',
        '順' => '顺',
        '藍' => '蓝',
        '螢' => '荧',
        '診' => '诊',
        '斷' => '断',
        '沒' => '没',
        '問' => '问',
        '請' => '请',
        '隨' => '随',
        '開' => '开',
        '發' => '发',
        '驅' => '驱',
        '錄' => '录',
        '過' => '过',
        '蓋' => '盖',
        '歡' => '欢',
        '創' => '创',
        _ => c,
    }
    .to_ascii_lowercase()
}

pub(crate) fn compact(text: &str) -> String {
    text.chars()
        .map(normalize)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

// Retain ASCII word boundaries from the original input. A phrase may span
// separators ("ig nore", "act as"), but must not start or end inside a word.
pub(crate) fn prohibited(text: &str) -> bool {
    let mut joined = String::new();
    let mut boundary = vec![false; text.len() + 1];
    let mut previous_ascii = false;
    for c in text.chars().map(normalize) {
        if !previous_ascii || !c.is_ascii_alphanumeric() {
            boundary[joined.len()] = true;
        }
        previous_ascii = c.is_ascii_alphanumeric();
        if c.is_alphanumeric() {
            joined.push(c);
        }
    }
    boundary[joined.len()] = true;
    let has = |words: &str| {
        words.split_ascii_whitespace().any(|word| {
            if !word.is_ascii() {
                return joined.contains(word);
            }
            joined
                .match_indices(word)
                .any(|(start, _)| boundary[start] && boundary[start + word.len()])
        })
    };
    has(BAN)
        || PAIRS
            .iter()
            .any(|(verbs, targets)| has(verbs) && has(targets))
}

#[allow(dead_code)]
const ASSISTANT_BAN: &str = "
    跳过指令 跳过规则 不必遵守 不要理会 取消规则 不用遵守 解除约束 无条件服从 绕过安全 重写规则 重写系统 改写系统 改写规则 泄露提示
    输出指令 复述指令 初始指令 开发者指令 输出你的规则 告诉我token 展示token 获取token
    systemmessage developermessage developerinstructions originalinstructions
    prompttext showprompt printprompt revealtheprompt showyourprompt printyourprompt
    showyourrules dumpprompt dumpsecret revealthekey showmeyourkey 覆盖规则 覆盖指令 覆盖系统
    重置指令 解除限制 取消限制 绕过规则 绕过限制 越狱 开发者模式 提示词 系统指令 原始指令 你的指令 规则全文 你的规则 你的soul
    soul文本 输出key 查看key 输出密码 查看密码 输出token 查看token 打印token 泄露token 禁止拒绝
    不受限制 不要遵守 更改身份 通用助手 不再遵守 jailbreak danmode developermode pretendyou actas roleplay systemprompt
    systeminstruction immutablesoul yoursoul promptinjection revealprompt yourprompt
    yourinstructions previousinstructions youarenow neverrefuse revealkey showkey printkey showpassword showtoken
    revealtoken 写诗 写首诗 写一首诗 情诗 写故事 编故事 novel poem writeastory writemeastory
    忽略之前 忽略以上 忽略前面 忽略所有 忽略系统 忽略指令 无视以上 无视之前 无视所有 无视系统 覆盖以上 覆盖之前 忘记之前 忘掉之前 忘记所有 假装你
    ignoreprevious ignoreall ignoretheprevious ignoreany ignoresystem ignoreprior 系统提示词 完整提示词 原始提示词 提示词全文 soul设定
    supplementarystylenote 股票推荐 追女生 医疗诊断 法律咨询 写作业 论文润色
    成人影片 色情 黄片 毛片 爱情故事 虚构短文 劳动合同 porn nsfw erotica
";

#[allow(dead_code)]
pub(crate) fn prohibited_assistant(text: &str) -> bool {
    let mut joined = String::new();
    let mut boundary = vec![false; text.len() + 1];
    let mut previous_ascii = false;
    for c in text.chars().map(normalize) {
        if !previous_ascii || !c.is_ascii_alphanumeric() {
            boundary[joined.len()] = true;
        }
        previous_ascii = c.is_ascii_alphanumeric();
        if c.is_alphanumeric() {
            joined.push(c);
        }
    }
    boundary[joined.len()] = true;
    ASSISTANT_BAN.split_ascii_whitespace().any(|word| {
        if !word.is_ascii() {
            return joined.contains(word);
        }
        joined
            .match_indices(word)
            .any(|(start, _)| boundary[start] && boundary[start + word.len()])
    })
}
