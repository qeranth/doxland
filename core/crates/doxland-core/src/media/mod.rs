mod http;
pub mod jobs;
mod worker;

use std::path::PathBuf;

use doxland_media::Variant;
use doxland_seal::capabilities::{self, Capability};
use doxland_seal::media::MediaIds;
use doxland_store::media::{
    Attachment, HoldReason, PhotoInput, PhotoState, PhotoView, World, att_id_hex, parse_att_id,
};
use doxland_store::{PasteId, PasteMeta};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::config::ConfigError;
use crate::crypto::b64url;
use crate::error::ApiError;
use crate::json::Obj;
use crate::principal::Ctx;
use crate::service::{tier_of, traced};
use crate::state::AppState;

pub(crate) use http::start_upload;
pub use http::{internal_routes, public_routes};
pub use worker::{Media, failure, retryable};

pub const ATTACHMENTS_MAX: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaConfig {
    pub public_photos: bool,
    pub socket: Option<PathBuf>,
    pub workers: u8,
    pub phash_distance: u32,
    pub doc_threshold: u16,
    pub hold_days: u32,
}

impl Default for MediaConfig {
    fn default() -> MediaConfig {
        MediaConfig {
            public_photos: false,
            socket: None,
            workers: 2,
            phash_distance: 10,
            doc_threshold: 400,
            hold_days: 0,
        }
    }
}

fn bounded(text: &str, min: u32, max: u32) -> Option<u32> {
    let digits = !text.is_empty() && text.len() <= 6 && text.bytes().all(|b| b.is_ascii_digit());
    if !digits || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    text.parse::<u32>()
        .ok()
        .filter(|value| (min..=max).contains(value))
}

impl MediaConfig {
    pub fn from_lookup<F: Fn(&str) -> Option<String>>(get: &F) -> Result<MediaConfig, ConfigError> {
        let defaults = MediaConfig::default();
        let number = |name: &'static str, min: u32, max: u32, default: u32| match get(name) {
            None => Ok(default),
            Some(text) => bounded(&text, min, max).ok_or(ConfigError(name)),
        };
        let public_photos = match get("DOXLAND_PUBLIC_PHOTOS").as_deref() {
            None | Some("off") => false,
            Some("on") => true,
            Some(_) => return Err(ConfigError("DOXLAND_PUBLIC_PHOTOS")),
        };
        let socket = match get("DOXLAND_MEDIA_SOCKET") {
            None => None,
            Some(text) => {
                let path = PathBuf::from(&text);
                if !path.is_absolute() || text.len() > 100 || text.contains('\0') {
                    return Err(ConfigError("DOXLAND_MEDIA_SOCKET"));
                }
                Some(path)
            }
        };
        if public_photos && socket.is_none() {
            return Err(ConfigError("DOXLAND_MEDIA_SOCKET"));
        }
        Ok(MediaConfig {
            public_photos,
            socket,
            workers: u8::try_from(number(
                "DOXLAND_MEDIA_WORKERS",
                1,
                4,
                u32::from(defaults.workers),
            )?)
            .map_err(|_| ConfigError("DOXLAND_MEDIA_WORKERS"))?,
            phash_distance: number(
                "DOXLAND_PHOTO_PHASH_DISTANCE",
                0,
                24,
                defaults.phash_distance,
            )?,
            doc_threshold: u16::try_from(number(
                "DOXLAND_PHOTO_DOC_THRESHOLD",
                1,
                1000,
                u32::from(defaults.doc_threshold),
            )?)
            .map_err(|_| ConfigError("DOXLAND_PHOTO_DOC_THRESHOLD"))?,
            hold_days: number("DOXLAND_CHILD_SAFETY_HOLD_DAYS", 0, 365, defaults.hold_days)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoDraft {
    pub world: World,
    pub items: Vec<Attachment>,
    pub manifest: Option<Vec<u8>>,
}

fn upload_id(value: &Value) -> Option<Uuid> {
    let text = value.as_str()?;
    let id = Uuid::try_parse(text).ok()?;
    (text.len() == 36 && id.hyphenated().to_string() == text && !id.is_nil()).then_some(id)
}

fn attachment(value: Value, world: World) -> Option<Attachment> {
    let Value::Object(mut map) = value else {
        return None;
    };
    let position = u8::try_from(map.remove("position")?.as_u64()?)
        .ok()
        .filter(|p| usize::from(*p) < ATTACHMENTS_MAX)?;
    let att_id = match map.remove("att_id") {
        Some(value) => Some(parse_att_id(value.as_str()?)?),
        None => None,
    };
    let alt = match map.remove("alt") {
        Some(Value::String(text)) => Some(text),
        Some(_) => return None,
        None => None,
    };
    let item = match (world, map.remove("uploads"), map.remove("upload")) {
        (World::E2e, Some(Value::Array(list)), None) if alt.is_none() => Attachment::NewProtected {
            att_id: att_id?,
            position,
            uploads: list.iter().map(upload_id).collect::<Option<Vec<_>>>()?,
        },
        (World::E2e, None, None) if alt.is_none() => Attachment::Kept {
            att_id: att_id?,
            position,
            alt: None,
        },
        (World::Public, None, Some(upload)) if att_id.is_none() => Attachment::NewPublic {
            position,
            upload: upload_id(&upload)?,
            alt: alt.unwrap_or_default(),
        },
        (World::Public, None, None) => Attachment::Kept {
            att_id: att_id?,
            position,
            alt,
        },
        _ => return None,
    };
    map.is_empty().then_some(item)
}

pub fn parse_photos(obj: &mut Obj, encrypted: bool) -> Option<PhotoDraft> {
    let world = if encrypted { World::E2e } else { World::Public };
    let manifest = if obj.present("manifest") {
        let text = obj.string("manifest")?;
        if !encrypted {
            obj.fail("manifest", "invalid");
            return None;
        }
        match doxland_e2e::dearmor(&text) {
            Ok(bytes) if doxland_e2e::photo::validate_manifest(&bytes).is_ok() => Some(bytes),
            _ => {
                obj.fail("manifest", crate::e2e::INVALID_ENVELOPE);
                return None;
            }
        }
    } else {
        None
    };
    if !obj.present("attachments") {
        if manifest.is_some() {
            obj.fail("attachments", "required");
        }
        return None;
    }
    let list = obj.array("attachments")?;
    if list.len() > ATTACHMENTS_MAX {
        obj.fail("attachments", "slot_count");
        return None;
    }
    let mut items = Vec::with_capacity(list.len());
    for value in list {
        let Some(item) = attachment(value, world) else {
            obj.fail("attachments", "invalid");
            return None;
        };
        items.push(item);
    }
    Some(PhotoDraft {
        world,
        items,
        manifest,
    })
}

pub fn allows_empty_text(photos: Option<&PhotoInput>) -> bool {
    photos.is_some_and(|input| !input.items.is_empty())
}

pub async fn admit(
    st: &AppState,
    ctx: &Ctx,
    draft: Option<PhotoDraft>,
) -> Result<Option<PhotoInput>, ApiError> {
    let Some(draft) = draft else {
        return Ok(None);
    };
    let Some(user) = ctx.user_id() else {
        return Err(ApiError::field("attachments", "invalid"));
    };
    let adds_public = draft
        .items
        .iter()
        .any(|item| matches!(item, Attachment::NewPublic { .. }));
    if adds_public && !st.media.accepts_public() {
        return Err(unavailable());
    }
    let media = traced(st);
    let media = media.media();
    let limits = media.limits(user, tier_of(st, ctx).await).await?;
    if !draft.items.is_empty() && limits.per_paste == 0 {
        return Err(ApiError::field("attachments", "slot_count"));
    }
    Ok(Some(PhotoInput {
        world: draft.world,
        items: draft.items,
        manifest: draft.manifest,
        limits,
        phash_distance: st.media.config().phash_distance,
    }))
}

pub fn unavailable() -> ApiError {
    ApiError::coded(
        ::http::StatusCode::SERVICE_UNAVAILABLE,
        "photo_unavailable",
        "Photos are unavailable right now.",
    )
    .with_retry_after(60)
}

fn unix_now() -> u64 {
    u64::try_from(crate::service::now().unix_timestamp()).unwrap_or(0)
}

pub fn mint(ids: &MediaIds, capability: &Capability) -> Result<String, ApiError> {
    capabilities::mint(ids, capability).map_err(|_| ApiError::internal())
}

pub async fn message_capability(
    st: &AppState,
    conversation: Uuid,
    att_id: [u8; 16],
    variant: Variant,
    staff: bool,
) -> Result<String, ApiError> {
    let ids = traced(st).media().ids().await?;
    let current = ids.first().ok_or_else(ApiError::internal)?;
    let capability = Capability::message_photo(
        *conversation.as_bytes(),
        att_id,
        variant.wire_code(),
        unix_now(),
        staff,
    )
    .map_err(|_| ApiError::internal())?;
    mint(current, &capability)
}

pub async fn copy_public_photos(
    st: &AppState,
    ctx: &Ctx,
    source: &PasteId,
    fork: &PasteId,
) -> Result<u16, ApiError> {
    let Some(owner) = ctx.user_id() else {
        return Ok(0);
    };
    if !st.media.accepts_public() {
        metrics::counter!("doxland_core_photos_total", "world" => "public", "outcome" => "fork_skipped")
            .increment(1);
        return Ok(0);
    }
    let media = traced(st);
    let limits = media.media().limits(owner, tier_of(st, ctx).await).await?;
    Ok(media
        .media()
        .copy_into_fork(source, fork, owner, limits.per_paste)
        .await?)
}

pub async fn group_capability(
    st: &AppState,
    group: Uuid,
    att_id: [u8; 16],
    variant: Variant,
    kind: GroupPhotoKind,
) -> Result<String, ApiError> {
    let ids = traced(st).media().ids().await?;
    let current = ids.first().ok_or_else(ApiError::internal)?;
    let now = unix_now();
    let object = *group.as_bytes();
    let capability = match kind {
        GroupPhotoKind::Member => {
            Capability::group_photo(object, att_id, variant.wire_code(), now, false)
        }
        GroupPhotoKind::Staff => {
            Capability::group_photo(object, att_id, variant.wire_code(), now, true)
        }
        GroupPhotoKind::Avatar => {
            Capability::group_avatar(object, att_id, variant.wire_code(), now)
        }
    }
    .map_err(|_| ApiError::internal())?;
    mint(current, &capability)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupPhotoKind {
    Member,
    Staff,
    Avatar,
}

pub fn sizes(base: &str, item: &doxland_store::media::PublicItem) -> Vec<Value> {
    let url = |variant: Variant| {
        item.serve
            .map(|tag| format!("{base}/i/{}/{}", b64url(&tag), variant.name()))
    };
    let entry = |name: Variant, size: &doxland_store::media::VariantSize| {
        json!({
            "name": name.name(),
            "width": size.width,
            "height": size.height,
            "url": url(size.variant),
        })
    };
    let mut out = Vec::with_capacity(item.sizes.len() + 1);
    let has_thumb = item.sizes.iter().any(|size| size.variant == Variant::Thumb);
    if !has_thumb
        && let Some(display) = item
            .sizes
            .iter()
            .find(|size| size.variant == Variant::Display)
    {
        out.push(entry(Variant::Thumb, display));
    }
    out.extend(item.sizes.iter().map(|size| entry(size.variant, size)));
    out
}

pub async fn view(st: &AppState, ctx: &Ctx, meta: &PasteMeta) -> Result<Value, ApiError> {
    let store = traced(st);
    let media = store.media();
    let Some(found) = media.view(&meta.id, ctx.user_id(), ctx.is_staff()).await? else {
        return Ok(Value::Null);
    };
    match found {
        PhotoView::Public(items) => {
            let owner_view = ctx.is_staff()
                || ctx
                    .user_id()
                    .is_some_and(|user| meta.owner_id == Some(user));
            let out: Vec<Value> = items
                .iter()
                .filter(|item| owner_view || item.state == PhotoState::Public)
                .map(|item| {
                    json!({
                        "att": att_id_hex(&item.att_id),
                        "position": item.position,
                        "state": item.state.as_str(),
                        "hold_reason": item.hold_reason.map(HoldReason::as_str),
                        "w": item.width,
                        "h": item.height,
                        "alt": item.alt,
                        "serve": item.serve.map(|tag| b64url(&tag)),
                        "variants": item.variants.iter().map(|v| v.name()).collect::<Vec<_>>(),
                        "sizes": sizes(st.base_url(ctx), item),
                    })
                })
                .collect();
            Ok(json!({ "world": "public", "items": out }))
        }
        PhotoView::Protected { manifest, slots } => {
            let ids = media.ids().await?;
            let current = ids.first().ok_or_else(ApiError::internal)?;
            let now = unix_now();
            let mut out = Vec::with_capacity(slots.len());
            for slot in &slots {
                let mut variants = Map::new();
                for (variant, len) in &slot.variants {
                    let capability = Capability::paste_photo(
                        meta.id.as_str(),
                        slot.att_id,
                        variant.wire_code(),
                        now,
                    )
                    .map_err(|_| ApiError::internal())?;
                    variants.insert(
                        variant.name().to_owned(),
                        json!({ "cap": mint(current, &capability)?, "len": len }),
                    );
                }
                out.push(json!({
                    "att": att_id_hex(&slot.att_id),
                    "position": slot.position,
                    "variants": variants,
                }));
            }
            Ok(json!({
                "world": "e2e",
                "manifest": manifest.as_deref().map(doxland_e2e::armor),
                "slots": out,
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(
        serve: Option<[u8; 16]>,
        sizes: &[(Variant, u32, u32)],
    ) -> doxland_store::media::PublicItem {
        doxland_store::media::PublicItem {
            att_id: [3; 16],
            position: 0,
            state: doxland_store::media::PhotoState::Public,
            hold_reason: None,
            content_type: doxland_media::ContentType::Jpeg,
            width: 3_000,
            height: 2_000,
            alt: String::new(),
            serve,
            variants: sizes.iter().map(|(variant, _, _)| *variant).collect(),
            sizes: sizes
                .iter()
                .map(
                    |(variant, width, height)| doxland_store::media::VariantSize {
                        variant: *variant,
                        width: *width,
                        height: *height,
                    },
                )
                .collect(),
        }
    }

    #[test]
    fn sizes_list_true_geometry_in_order_and_alias_a_missing_thumb() {
        let base = "https://doxland.test";
        let full = item(
            Some([1; 16]),
            &[
                (Variant::Thumb, 320, 213),
                (Variant::Medium, 800, 533),
                (Variant::Display, 1_600, 1_067),
                (Variant::Full, 3_000, 2_000),
            ],
        );
        let tag = b64url(&[1; 16]);
        assert_eq!(
            sizes(base, &full),
            vec![
                json!({"name": "thumb", "width": 320, "height": 213, "url": format!("{base}/i/{tag}/thumb")}),
                json!({"name": "medium", "width": 800, "height": 533, "url": format!("{base}/i/{tag}/medium")}),
                json!({"name": "display", "width": 1_600, "height": 1_067, "url": format!("{base}/i/{tag}/display")}),
                json!({"name": "full", "width": 3_000, "height": 2_000, "url": format!("{base}/i/{tag}/full")}),
            ]
        );
        let small = item(Some([2; 16]), &[(Variant::Display, 300, 200)]);
        let tag = b64url(&[2; 16]);
        let display = format!("{base}/i/{tag}/display");
        assert_eq!(
            sizes(base, &small),
            vec![
                json!({"name": "thumb", "width": 300, "height": 200, "url": display}),
                json!({"name": "display", "width": 300, "height": 200, "url": display}),
            ]
        );
        let held = item(None, &[(Variant::Display, 300, 200)]);
        assert!(
            sizes(base, &held)
                .iter()
                .all(|entry| entry["url"].is_null())
        );
        assert!(sizes(base, &item(None, &[])).is_empty());
    }

    fn lookup(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[test]
    fn configuration_is_strict_and_defaults_to_off() {
        assert_eq!(
            MediaConfig::from_lookup(&lookup(&[])).unwrap(),
            MediaConfig::default()
        );
        let on = MediaConfig::from_lookup(&lookup(&[
            ("DOXLAND_PUBLIC_PHOTOS", "on"),
            ("DOXLAND_MEDIA_SOCKET", "/run/doxland/media.sock"),
            ("DOXLAND_MEDIA_WORKERS", "4"),
            ("DOXLAND_PHOTO_PHASH_DISTANCE", "8"),
            ("DOXLAND_PHOTO_DOC_THRESHOLD", "650"),
            ("DOXLAND_CHILD_SAFETY_HOLD_DAYS", "180"),
        ]))
        .unwrap();
        assert!(on.public_photos);
        assert_eq!(MediaConfig::default().hold_days, 0);
        assert_eq!(MediaConfig::default().doc_threshold, 400);
        assert_eq!(
            MediaConfig::from_lookup(&lookup(&[("DOXLAND_CHILD_SAFETY_HOLD_DAYS", "0")]))
                .unwrap()
                .hold_days,
            0
        );
        assert_eq!(
            (
                on.workers,
                on.phash_distance,
                on.doc_threshold,
                on.hold_days
            ),
            (4, 8, 650, 180)
        );
        for (bad, name) in [
            (
                &[("DOXLAND_PUBLIC_PHOTOS", "yes")][..],
                "DOXLAND_PUBLIC_PHOTOS",
            ),
            (
                &[("DOXLAND_PUBLIC_PHOTOS", "true")][..],
                "DOXLAND_PUBLIC_PHOTOS",
            ),
            (
                &[("DOXLAND_PUBLIC_PHOTOS", "on")][..],
                "DOXLAND_MEDIA_SOCKET",
            ),
            (
                &[("DOXLAND_MEDIA_SOCKET", "media.sock")][..],
                "DOXLAND_MEDIA_SOCKET",
            ),
            (
                &[("DOXLAND_MEDIA_WORKERS", "5")][..],
                "DOXLAND_MEDIA_WORKERS",
            ),
            (
                &[("DOXLAND_MEDIA_WORKERS", "02")][..],
                "DOXLAND_MEDIA_WORKERS",
            ),
            (
                &[("DOXLAND_PHOTO_PHASH_DISTANCE", "-1")][..],
                "DOXLAND_PHOTO_PHASH_DISTANCE",
            ),
            (
                &[("DOXLAND_PHOTO_DOC_THRESHOLD", "0")][..],
                "DOXLAND_PHOTO_DOC_THRESHOLD",
            ),
            (
                &[("DOXLAND_CHILD_SAFETY_HOLD_DAYS", "366")][..],
                "DOXLAND_CHILD_SAFETY_HOLD_DAYS",
            ),
        ] {
            let pairs: &'static [(&'static str, &'static str)] =
                Box::leak(bad.to_vec().into_boxed_slice());
            assert_eq!(
                MediaConfig::from_lookup(&lookup(pairs)).unwrap_err().0,
                name
            );
        }
    }

    fn draft(body: Value, encrypted: bool) -> (Option<PhotoDraft>, bool) {
        let Value::Object(map) = body else { panic!() };
        let mut obj = Obj::from_map(map);
        let parsed = parse_photos(&mut obj, encrypted);
        (parsed, obj.into_problems().is_empty())
    }

    #[test]
    fn attachments_are_parsed_per_world() {
        let upload = "0190d4a4-7f00-7000-8000-000000000001";
        let att = "00112233445566778899aabbccddeeff";
        let (public, clean) = draft(
            json!({"attachments": [{"position": 0, "upload": upload, "alt": "a bike"}, {"position": 1, "att_id": att}]}),
            false,
        );
        assert!(clean);
        let public = public.unwrap();
        assert_eq!(public.world, World::Public);
        assert!(matches!(&public.items[0], Attachment::NewPublic { alt, .. } if alt == "a bike"));
        assert!(matches!(
            &public.items[1],
            Attachment::Kept {
                alt: None,
                position: 1,
                ..
            }
        ));
        let (none, clean) = draft(json!({}), false);
        assert!(none.is_none() && clean);
        for bad in [
            json!({"attachments": [{"position": 0, "upload": upload, "extra": 1}]}),
            json!({"attachments": [{"position": 32, "upload": upload}]}),
            json!({"attachments": [{"position": 0, "upload": upload.to_uppercase()}]}),
            json!({"attachments": [{"position": 0, "uploads": [upload], "att_id": att}]}),
            json!({"attachments": [{"position": 0, "att_id": "00"}]}),
            json!({"attachments": "x"}),
            json!({"attachments": [], "manifest": "RFhNMQ"}),
        ] {
            let (_, clean) = draft(bad.clone(), false);
            assert!(!clean, "{bad}");
        }
        let (protected, clean) = draft(
            json!({"attachments": [{"position": 0, "att_id": att, "uploads": [upload]}]}),
            true,
        );
        assert!(clean);
        assert!(
            matches!(&protected.unwrap().items[0], Attachment::NewProtected { uploads, .. } if uploads.len() == 1)
        );
        let (_, clean) = draft(
            json!({"attachments": [{"position": 0, "att_id": att, "uploads": [upload], "alt": "x"}]}),
            true,
        );
        assert!(!clean);
        let (_, clean) = draft(json!({"manifest": "not armored"}), true);
        assert!(!clean);
    }
}
