//! 연구 설정 settings.json. 모르는 칸은 보존한다.
use crate::Home;
use anyhow::Result;
use serde_json::{Value, json};

#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub engine: String,
    pub models: serde_json::Map<String, Value>,
    pub fallback: String,
    pub custom_url: String,
    pub web_base: String,
    pub purpose: String,
    pub depth: String,
    pub cats: Option<Vec<String>>,
    pub sermon_options: Value,
    pub cli_ok: Value,
}

/// 처음 쓰는 AI: 이 PC의 클로드 구독, 모델 Sonnet.
pub const DEFAULT_ENGINE: &str = "claude";
pub const DEFAULT_CLAUDE_MODEL: &str = "sonnet";

/// 기본 AI 규칙의 판. settings.json 의 `ai_rev` 가 이보다 낮으면 한 번 옮긴다.
pub const AI_REV: u64 = 1;

/// 0.5.10: 챗GPT 구독을 기본·자동 대체에서 뺐다. 그 전에 저장한 설정만 한 번 옮긴다.
/// 옮긴 뒤 사용자가 챗GPT 구독을 직접 고르면 그대로 둔다.
fn migrate(v: &mut Value) {
    let Some(o) = v.as_object_mut() else { return };
    if o.get("ai_rev").and_then(|x| x.as_u64()).unwrap_or(0) >= AI_REV {
        return;
    }
    if o.get("engine").and_then(|x| x.as_str()) == Some("codex") {
        o.insert("engine".into(), json!(DEFAULT_ENGINE));
        let models = o.entry("models").or_insert_with(|| json!({}));
        if let Some(m) = models.as_object_mut() {
            m.insert(DEFAULT_ENGINE.into(), json!(DEFAULT_CLAUDE_MODEL));
        }
    }
    if o.get("fallback").and_then(|x| x.as_str()) == Some("codex") {
        o.insert("fallback".into(), json!(""));
    }
    o.insert("ai_rev".into(), json!(AI_REV));
}

fn read_value(home: &Home) -> Value {
    let mut v: Value = std::fs::read(settings_path(home))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Object(Default::default()));
    migrate(&mut v);
    v
}

pub fn settings_path(home: &Home) -> std::path::PathBuf {
    crate::study::study_dir(home).join("settings.json")
}

impl Settings {
    pub fn from_value(v: &Value) -> Settings {
        Settings {
            engine: v.get("engine").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).unwrap_or(DEFAULT_ENGINE).to_string(),
            models: v.get("models").and_then(|x| x.as_object()).cloned().unwrap_or_default(),
            fallback: v.get("fallback").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            custom_url: v.get("custom_url").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            web_base: v.get("web_base").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            purpose: v.get("purpose").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            depth: v.get("depth").and_then(|x| x.as_str()).unwrap_or("normal").to_string(),
            cats: v.get("cats").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()),
            sermon_options: v.get("sermon_options").cloned().unwrap_or(Value::Null),
            cli_ok: v.get("cli_ok").cloned().unwrap_or(Value::Object(Default::default())),
        }
    }

    pub fn to_value(&self) -> Value {
        json!({
            "engine": self.engine,
            "models": self.models,
            "fallback": self.fallback,
            "custom_url": self.custom_url,
            "web_base": self.web_base,
            "purpose": self.purpose,
            "depth": self.depth,
            "cats": self.cats.clone(),
            "sermon_options": self.sermon_options.clone(),
            "cli_ok": self.cli_ok.clone(),
        })
    }

    /// `engine` 이 사용 한도에 걸렸을 때 이어서 쓸 AI. None 이면 알리고 멈춘다.
    /// 클로드 구독이 한도에 걸리면 언제나 멈춘다. 저절로 넘어가는 곳은 클로드 구독뿐이라
    /// 유료 API 나 챗GPT 구독으로는 넘어가지 않는다.
    pub fn limit_fallback(&self, engine: &str) -> Option<&'static str> {
        (self.fallback == DEFAULT_ENGINE && engine != DEFAULT_ENGINE).then_some(DEFAULT_ENGINE)
    }

    /// 엔진 id → 모델(설정. 없으면 내장 기본).
    pub fn model_for(&self, engine: &str, default: &str) -> String {
        self.models
            .get(engine)
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| default.to_string())
    }
}

/// settings.json 을 읽는다. 없으면 기본값.
pub fn load(home: &Home) -> Settings {
    Settings::from_value(&read_value(home))
}

/// 설정 통째로 저장(모르는 칸 보존). 들어온 객체에 없는 칸은 기존 값을 유지한다.
pub fn save(home: &Home, patch: &Value) -> Result<Settings> {
    let mut cur = read_value(home);
    if let (Some(dst), Some(src)) = (cur.as_object_mut(), patch.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    let d = crate::study::study_dir(home);
    std::fs::create_dir_all(&d)?;
    let tmp = settings_path(home).with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&cur)?)?;
    std::fs::rename(&tmp, settings_path(home))?;
    Ok(Settings::from_value(&cur))
}
