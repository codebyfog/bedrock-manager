use super::{
    account::{form, post},
    *,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use p256::{
    ecdsa::{Signature, SigningKey, signature::Signer},
    elliptic_curve::rand_core::OsRng,
};
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

struct Identity {
    key: SigningKey,
    id: String,
    proof: Value,
}

impl Identity {
    fn load(root: &Path) -> Result<Self> {
        let path = root.join("device-key");
        let key = if path.exists() {
            SigningKey::from_slice(&fs::read(&path)?)
                .map_err(|_| anyhow::anyhow!("Invalid device key"))?
        } else {
            let key = SigningKey::random(&mut OsRng);
            atomic(&path, &key.to_bytes())?;
            key
        };
        let path = root.join("device-id");
        let id = if path.exists() {
            fs::read_to_string(path)?
        } else {
            let id = format!(
                "{{{}}}",
                fs::read_to_string("/proc/sys/kernel/random/uuid")?.trim()
            );
            atomic(&path, id.as_bytes())?;
            id
        };
        let point = key.verifying_key().to_encoded_point(false);
        let proof = json!({"alg":"ES256","crv":"P-256","kty":"EC","use":"sig","x":STANDARD.encode(point.x().unwrap()),"y":STANDARD.encode(point.y().unwrap())});
        Ok(Self { key, id, proof })
    }
    fn request(&self, endpoint: &str, body: Value) -> Result<Value> {
        let url = url::Url::parse(endpoint)?;
        let time = SystemTime::now().duration_since(UNIX_EPOCH)?;
        let timestamp = ((time.as_secs() + 11644473600) * 10_000_000
            + u64::from(time.subsec_nanos() / 100))
        .to_be_bytes();
        let ver = 1u32.to_be_bytes();
        let body = serde_json::to_vec(&body)?;
        let mut message = Vec::new();
        for field in [
            &ver[..],
            &timestamp,
            b"POST",
            url.path().as_bytes(),
            b"",
            &body,
        ] {
            message.extend_from_slice(field);
            message.push(0);
        }
        let signature: Signature = self.key.sign(&message);
        let header = STANDARD.encode([&ver[..], &timestamp, &signature.to_bytes()].concat());
        post(
            endpoint,
            &[
                "Content-Type: application/json".into(),
                "x-xbl-contract-version: 1".into(),
                "User-Agent: XAL Xbox Live Game (Windows; SDK; 1.0.0.0)".into(),
                format!("Signature: {header}"),
            ],
            &body,
        )
    }
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .with_context(|| format!("Xbox did not return {k}"))
}
fn expiry(payload: &mut Value, key: &str, response: &Value) -> Result<()> {
    let iso = field(response, "NotAfter")?;
    let stamp = chrono::DateTime::parse_from_rfc3339(iso)?.timestamp();
    ensure!(
        stamp > chrono::Utc::now().timestamp() + 30,
        "Xbox returned an expired session"
    );
    payload[key] = json!(iso);
    payload[format!("{key}_epoch")] = json!(stamp.to_string());
    Ok(())
}
impl Backend {
    pub(super) fn online_session(&self) -> Result<NamedTempFile> {
        let path = self.root.join("xbox.session");
        let refresh = fs::read_to_string(&path)?;
        let session = form(
            "https://login.live.com/oauth20_token.srf",
            &[
                ("client_id", "0000000048183522"),
                ("scope", "service::user.auth.xboxlive.com::MBI_SSL"),
                ("grant_type", "refresh_token"),
                ("refresh_token", &refresh),
            ],
        )?;
        let access = field(&session, "access_token")?;
        if let Some(new) = session["refresh_token"].as_str() {
            atomic(&path, new.as_bytes())?;
        }
        let device = Identity::load(&self.root)?;
        let d=device.request("https://device.auth.xboxlive.com/device/authenticate",json!({"RelyingParty":"http://auth.xboxlive.com","TokenType":"JWT","Properties":{"AuthMethod":"ProofOfPossession","Id":device.id,"DeviceType":"Win32","Version":"10.0.22631","ProofKey":device.proof}}))?;
        let dt = field(&d, "Token")?;
        let user=device.request("https://user.auth.xboxlive.com/user/authenticate",json!({"RelyingParty":"http://auth.xboxlive.com","TokenType":"JWT","Properties":{"AuthMethod":"RPS","SiteName":"user.auth.xboxlive.com","RpsTicket":format!("t={access}")}}))?;
        let ut = field(&user, "Token")?;
        let point = device.key.verifying_key().to_encoded_point(false);
        let mut blob = b"ECS2\x20\x00\x00\x00".to_vec();
        blob.extend_from_slice(&point.as_bytes()[1..]);
        blob.extend_from_slice(&device.key.to_bytes());
        let mut payload = json!({"device_id":device.id,"ecc_private_blob_b64":STANDARD.encode(blob),"device_token":dt,"user_token":ut,"obtained":chrono::Utc::now().timestamp()});
        expiry(&mut payload, "user_token_expiry", &user)?;
        expiry(&mut payload, "device_token_expiry", &d)?;
        for (name, rp) in [
            ("xbl", "http://xboxlive.com"),
            ("sisu", "https://b980a380.minecraft.playfabapi.com/"),
            ("mp", "https://multiplayer.minecraft.net/"),
            ("realms", "https://pocket.realms.minecraft.net/"),
            ("lic", "http://licensing.xboxlive.com"),
        ] {
            let mut auth=device.request("https://sisu.xboxlive.com/authorize",json!({"AccessToken":format!("t={access}"),"AppId":"0000000048183522","deviceToken":dt,"Sandbox":"RETAIL","UseModernGamertag":true,"SiteName":"user.auth.xboxlive.com","RelyingParty":rp,"ProofKey":device.proof}))?["AuthorizationToken"].take();
            if auth["Token"].as_str().is_none() {
                auth=device.request("https://xsts.auth.xboxlive.com/xsts/authorize",json!({"RelyingParty":rp,"TokenType":"JWT","Properties":{"SandboxId":"RETAIL","UserTokens":[ut],"DeviceToken":dt,"ProofKey":device.proof}}))?;
            }
            let claims = &auth["DisplayClaims"]["xui"][0];
            payload[format!("{name}_token")] = json!(field(&auth, "Token")?);
            payload[format!("{name}_uhs")] = json!(field(claims, "uhs")?);
            payload[format!("{name}_rp")] = json!(rp);
            expiry(
                &mut payload,
                if name == "xbl" {
                    "xbl_token_expiry".to_string()
                } else {
                    format!("{name}_expiry")
                }
                .as_str(),
                &auth,
            )?;
            if name == "xbl" {
                if let Some(prv) = claims.get("prv") {
                    let raw = match prv {
                        Value::String(s) => s.clone(),
                        Value::Array(a) => a
                            .iter()
                            .filter_map(|v| {
                                v.as_u64()
                                    .map(|n| n.to_string())
                                    .or_else(|| v.as_str().map(str::to_owned))
                            })
                            .collect::<Vec<_>>()
                            .join(" "),
                        _ => String::new(),
                    };
                    let values = raw
                        .split(|c: char| c == ',' || c.is_whitespace())
                        .filter_map(|v| v.parse::<u32>().ok())
                        .collect::<std::collections::BTreeSet<_>>();
                    payload["xbl_privileges"] = json!(
                        values
                            .iter()
                            .map(u32::to_string)
                            .collect::<Vec<_>>()
                            .join(" ")
                    );
                }

                for (k, dest) in [
                    ("xid", "xbl_xuid"),
                    ("gtg", "xbl_gamertag"),
                    ("agg", "xbl_age_group"),
                    ("mgt", "xbl_modern_gamertag"),
                    ("mgs", "xbl_modern_gamertag_suffix"),
                    ("umg", "xbl_unique_modern_gamertag"),
                ] {
                    if let Some(v) = claims.get(k) {
                        payload[dest] = v.clone();
                    }
                }
            }
        }
        let tmp = NamedTempFile::new_in(&self.root)?;
        serde_json::to_writer(tmp.as_file(), &payload)?;
        Ok(tmp)
    }
}
