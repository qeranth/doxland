use std::sync::Arc;

use doxland_intel::Detection;
use doxland_seal::tags::CoreIds;
use doxland_store::crews::{CrewBinding, PasteMode};
use doxland_store::media::{Attachment, PhotoInput};
use doxland_store::{
    BlobHash, Display, Expiry, ForkRef, HashKind, IdempotencyRecord, IdempotentTx, IntelRow,
    InvalidValue, MAX_VIEWS_LIMIT, NewIdempotency, NewPaste, PasteId, PasteMeta, PasteStatus,
    REVISIONS_MAX, SearchConfig, StoreError, Tier, TierRule, UserId, Visibility,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::crypto::{b64url_decode, ct_eq, random_bytes, sha256};
use crate::e2e::{self, E2eObject};
use crate::error::{ApiError, FieldErrors};
use crate::intel::{self, Source, Summarized};
use crate::json::{Obj, Problems};
use crate::media::PhotoDraft;
use crate::model::DetectionOut;
use crate::pow::Scope;
use crate::principal::{Ctx, Principal, Surface};
use crate::ranks;
use crate::ratelimit::Class;
use crate::service::display::{self, SyntaxPlan, TEXT};
use crate::service::idempotency::{self, FingerprintInput, IdempotencyKey};
use crate::service::pastes;
use crate::service::pow::{self as pow_service, Solution};
use crate::service::{
    detect, ensure_not_banned, limit_actor, now, paste_value, traced, writer_tier,
};
use crate::state::AppState;
use crate::tokens;
use crate::validate;

const CREATE_ATTEMPTS: usize = 4;
pub const AUTO: &str = "auto";

#[derive(Debug)]
pub struct Created {
    pub meta: PasteMeta,
    pub delete_token: Option<String>,
    pub detection: Option<Detection>,
}

#[derive(Debug)]
pub enum Creation {
    Created(Box<Created>),
    Replayed {
        response: Value,
        delete_token: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyntaxChoice {
    Auto,
    Chosen(String),
}

impl SyntaxChoice {
    pub fn parse(raw: &str) -> Option<SyntaxChoice> {
        if raw == AUTO {
            Some(SyntaxChoice::Auto)
        } else {
            doxland_intel::language(raw)
                .map(|language| SyntaxChoice::Chosen(language.id.to_owned()))
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            SyntaxChoice::Auto => AUTO,
            SyntaxChoice::Chosen(id) => id,
        }
    }

    pub fn plain_text(&self) -> bool {
        match self {
            SyntaxChoice::Auto => true,
            SyntaxChoice::Chosen(id) => id == TEXT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkInput {
    pub paste_id: PasteId,
    pub revision: i32,
}

struct CreateInput {
    title: String,
    content: String,
    syntax: SyntaxChoice,
    display: Display,
    plan: SyntaxPlan,
    expiry: Expiry,
    visibility: Visibility,
    burn_after_read: bool,
    encrypted: bool,
    comments_enabled: bool,
    pow: Option<Solution>,
    max_views: Option<i32>,
    fork_of: Option<ForkInput>,
    e2e: Option<E2eObject>,
    vault_entry: Option<Vec<u8>>,
    photos: Option<PhotoDraft>,
    crew: Option<CrewChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CrewChoice {
    id: Uuid,
    mode: PasteMode,
    entry: Option<Vec<u8>>,
}

struct RawExtras {
    photos: Option<PhotoDraft>,
    crew: Option<Obj>,
    crew_entry: Option<String>,
}

fn take_extras(obj: &mut Obj, internal: bool, encrypted: Option<bool>) -> RawExtras {
    if !internal {
        return RawExtras {
            photos: crate::media::parse_photos(obj, encrypted == Some(true)),
            crew: None,
            crew_entry: None,
        };
    }
    RawExtras {
        photos: crate::media::parse_photos(obj, encrypted == Some(true)),
        crew: obj.nullable_object_member("crew", false).flatten(),
        crew_entry: obj.nullable_string_member("crew_entry", false).flatten(),
    }
}

fn finish_extras(
    problems: &mut Problems,
    raw: RawExtras,
    content: Option<&str>,
    (visibility, burn_after_read, max_views, encrypted): Protection,
) -> (Option<PhotoDraft>, Option<CrewChoice>) {
    check_content(problems, content, raw.photos.as_ref());
    let crew = parse_crew(problems, raw.crew, raw.crew_entry);
    let ephemeral = burn_after_read == Some(true) || max_views.is_some();
    check_crew(problems, crew.as_ref(), (visibility, encrypted, ephemeral));
    (raw.photos, crew)
}

fn parse_crew(
    problems: &mut Problems,
    raw: Option<Obj>,
    entry: Option<String>,
) -> Option<CrewChoice> {
    let entry = match entry {
        None => None,
        Some(text) => match b64url_decode(&text) {
            Some(bytes) if bytes.len() == doxland_store::crews::PASTE_ENTRY_LEN => Some(bytes),
            _ => {
                problems.add("crew_entry", "invalid");
                return None;
            }
        },
    };
    let Some(mut obj) = raw else {
        if entry.is_some() {
            problems.add("crew_entry", "invalid");
        }
        return None;
    };
    let id = obj.string("id");
    let mode = obj.string("mode");
    let inner = obj.finish();
    let id = id.and_then(|text| {
        Uuid::parse_str(&text)
            .ok()
            .filter(|id| id.hyphenated().to_string() == text)
    });
    let mode = match mode.as_deref() {
        Some("public") => Some(PasteMode::Public),
        Some("members") => Some(PasteMode::Members),
        _ => None,
    };
    if let (true, Some(id), Some(mode)) = (inner.is_empty(), id, mode) {
        Some(CrewChoice { id, mode, entry })
    } else {
        problems.add("crew", "invalid");
        None
    }
}

fn check_crew(
    problems: &mut Problems,
    crew: Option<&CrewChoice>,
    (visibility, encrypted, ephemeral): (Option<Visibility>, Option<bool>, bool),
) {
    match crew {
        None if visibility == Some(Visibility::Crew) => {
            problems.add("visibility", "crew_options");
        }
        None => {}
        Some(choice) if choice.mode == PasteMode::Members => {
            if visibility != Some(Visibility::Crew) || ephemeral {
                problems.add("visibility", "crew_options");
            }
            if encrypted == Some(false) {
                problems.add("content", "crew_mode");
            }
            if choice.entry.is_none() {
                problems.add("crew_entry", "required");
            }
        }
        Some(choice) => {
            if visibility != Some(Visibility::Public) {
                problems.add("visibility", "crew_options");
            }
            if choice.entry.is_some() {
                problems.add("crew_entry", "invalid");
            }
        }
    }
}

fn photos_value(draft: &PhotoDraft) -> Value {
    let items: Vec<Value> = draft
        .items
        .iter()
        .map(|item| match item {
            Attachment::NewProtected {
                att_id,
                position,
                uploads,
            } => json!(["protected", hex::encode(att_id), position, uploads]),
            Attachment::Kept {
                att_id,
                position,
                alt,
            } => json!(["kept", hex::encode(att_id), position, alt]),
            Attachment::NewPublic {
                position,
                upload,
                alt,
            } => json!(["public", position, upload, alt]),
        })
        .collect();
    let manifest = draft
        .manifest
        .as_deref()
        .map(|bytes| hex::encode(sha256(bytes)));
    json!([draft.world.as_str(), items, manifest])
}

fn extras_digest(photos: Option<&PhotoDraft>, crew: Option<&CrewChoice>) -> Option<[u8; 32]> {
    if photos.is_none() && crew.is_none() {
        return None;
    }
    let crew = crew.map(|choice| {
        json!([
            choice.id,
            choice.mode.as_str(),
            choice
                .entry
                .as_deref()
                .map(|entry| hex::encode(sha256(entry)))
        ])
    });
    let canonical = json!([photos.map(photos_value), crew]);
    Some(sha256(canonical.to_string().as_bytes()))
}

struct Extras {
    photos: Option<PhotoInput>,
    crew: Option<CrewBinding>,
}

impl CreateInput {
    fn fingerprint(&self, ids: &CoreIds) -> [u8; 32] {
        idempotency::fingerprint(
            ids,
            &FingerprintInput {
                burn_after_read: self.burn_after_read,
                comments_enabled: self.comments_enabled,
                content: &self.content,
                encrypted: self.encrypted,
                expiry: self.expiry.as_str(),
                has_password: false,
                syntax: self.syntax.as_str(),
                display: self.display.as_str(),
                title: &self.title,
                visibility: self.visibility.as_str(),
                fork_of: self
                    .fork_of
                    .as_ref()
                    .map(|fork| (fork.paste_id.as_str(), fork.revision)),
                max_views: self.max_views,
                extras: extras_digest(self.photos.as_ref(), self.crew.as_ref()),
            },
        )
    }
}

pub fn parse_revision_number(value: i64) -> Option<i32> {
    i32::try_from(value)
        .ok()
        .filter(|n| (1..=REVISIONS_MAX).contains(n))
}

fn parse_fork(raw: Option<Obj>, problems: &mut Problems) -> Option<ForkInput> {
    let mut obj = raw?;
    let paste_id = obj.string("paste_id");
    let revision = obj.integer("revision");
    let unlock_token = obj.nullable_string_member("unlock_token", false);
    let inner = obj.finish();
    let paste_id = paste_id.and_then(|id| PasteId::parse(&id).ok());
    let revision = revision.and_then(parse_revision_number);
    if let (true, Some(paste_id), Some(revision), Some(None)) =
        (inner.is_empty(), paste_id, revision, unlock_token)
    {
        Some(ForkInput { paste_id, revision })
    } else {
        problems.add("fork_of", "invalid");
        None
    }
}

fn parse_max_views(raw: Option<i64>, burn: Option<bool>, problems: &mut Problems) -> Option<i32> {
    let value = raw?;
    let parsed = i32::try_from(value)
        .ok()
        .filter(|n| (1..=MAX_VIEWS_LIMIT).contains(n));
    if parsed.is_none() {
        problems.add("max_views", "invalid");
    } else if burn == Some(true) {
        problems.add("max_views", "conflicts_burn");
    }
    parsed
}

#[derive(Clone, Copy)]
struct Sealed<'a> {
    title: Option<&'a str>,
    syntax: Option<&'a SyntaxChoice>,
    content: Option<&'a str>,
    e2e: Option<&'a Map<String, Value>>,
}

impl<'a> Sealed<'a> {
    fn of(
        title: Option<&'a str>,
        syntax: Option<&'a SyntaxChoice>,
        content: Option<&'a str>,
    ) -> Sealed<'a> {
        Sealed {
            title,
            syntax,
            content,
            e2e: None,
        }
    }
}

fn check_encrypted(problems: &mut Problems, sealed: &Sealed<'_>) -> Option<E2eObject> {
    if sealed.syntax.is_some_and(|syntax| !syntax.plain_text()) {
        problems.add("syntax", "encrypted_requires_text");
    }
    if sealed.title.is_some_and(|title| !title.is_empty()) {
        problems.add("title", "encrypted_title_sealed");
    }
    let content = sealed.content.filter(|_| !problems.has("content"))?;
    let info = match e2e::check_envelope(content) {
        Ok(info) => info,
        Err(code) => {
            problems.add("content", code);
            return None;
        }
    };
    match e2e::check_create(&info, sealed.e2e) {
        Ok(object) => object,
        Err(errors) => {
            for (field, code) in errors {
                problems.add(field, code);
            }
            None
        }
    }
}

fn parse_e2e(
    problems: &mut Problems,
    encrypted: Option<bool>,
    member: Option<&Map<String, Value>>,
    sealed: &Sealed<'_>,
) -> Option<E2eObject> {
    if encrypted == Some(true) {
        return check_encrypted(
            problems,
            &Sealed {
                e2e: member,
                ..*sealed
            },
        );
    }
    if member.is_some() {
        problems.add("e2e", "invalid");
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Requested {
    Implied,
    Chosen(Display),
}

fn take_display(obj: &mut Obj, internal: bool) -> Option<Requested> {
    let Some(raw) = obj.nullable_string_member("display", internal)? else {
        if internal {
            obj.fail("display", "required");
            return None;
        }
        return Some(Requested::Implied);
    };
    if let Some(found) = display::parse(&raw) {
        Some(Requested::Chosen(found))
    } else {
        obj.fail("display", "unknown_display");
        None
    }
}

fn plan_display(
    problems: &mut Problems,
    requested: Option<Requested>,
    syntax: Option<&SyntaxChoice>,
    encrypted: Option<bool>,
) -> Option<(Display, SyntaxPlan)> {
    let syntax = syntax?;
    let display = match requested? {
        Requested::Implied => display::implied(syntax),
        Requested::Chosen(display) => display,
    };
    let plan = display::plan(display, Some(syntax), encrypted == Some(true), problems);
    Some((display, plan))
}

fn check_content(problems: &mut Problems, content: Option<&str>, photos: Option<&PhotoDraft>) {
    if content == Some("") && photos.is_some_and(|draft| !draft.items.is_empty()) {
        return;
    }
    if let Some(Err(code)) = content.map(validate::content) {
        problems.add("content", code);
    }
}

fn parse_visibility(problems: &mut Problems, raw: Option<String>, ctx: &Ctx) -> Option<Visibility> {
    let visibility = problems.parse(raw, "visibility", "unknown_visibility", |s| {
        Visibility::parse(s).ok()
    });
    if visibility == Some(Visibility::Private) && !ctx.is_signed_in() {
        problems.add("visibility", "private_requires_account");
    }
    visibility
}

fn refuse_password(problems: &mut Problems, raw: Option<&String>) {
    if raw.is_some() {
        problems.add("password", e2e::E2E_REQUIRED);
    }
}

type Protection = (Option<Visibility>, Option<bool>, Option<i32>, Option<bool>);

fn require_encryption(problems: &mut Problems, password: Option<&String>, protection: Protection) {
    refuse_password(problems, password);
    let (Some(visibility), Some(burn), max_views, Some(encrypted)) = protection else {
        return;
    };
    if encrypted && visibility == Visibility::Public {
        problems.add("visibility", e2e::E2E_NOT_PUBLIC);
    }
    if !encrypted
        && e2e::protected_by(visibility, false, burn, max_views)
        && !problems.has("content")
    {
        problems.add("content", e2e::E2E_REQUIRED);
    }
}

fn parse_vault_entry(
    problems: &mut Problems,
    raw: Option<String>,
    ctx: &Ctx,
    encrypted: Option<bool>,
) -> Option<Vec<u8>> {
    let text = raw?;
    let user = matches!(ctx.principal, Principal::User(_));
    match doxland_e2e::account::dearmor_entry(&text) {
        Ok(entry) if user && encrypted == Some(true) && &entry[..4] == b"AKE1" && entry[4] == 1 => {
            Some(entry.to_vec())
        }
        _ => {
            problems.add("vault_entry", e2e::INVALID);
            None
        }
    }
}

#[derive(Debug, Default)]
struct TierMeta {
    content_limit: Option<usize>,
    expiry: Option<Tier>,
}

impl TierMeta {
    fn check(self, problems: Problems) -> Result<(), ApiError> {
        let mut meta = Map::new();
        if let Some(limit) = self.content_limit {
            meta.insert("content".to_owned(), serde_json::json!({"limit": limit}));
        }
        if let Some(tier) = self.expiry {
            meta.insert(
                "expiry".to_owned(),
                serde_json::json!({"allowed": ranks::allowed_expiries(tier)}),
            );
        }
        problems.check().map_err(|error| {
            if meta.is_empty() {
                error
            } else {
                error.with_fields_meta(Value::Object(meta))
            }
        })
    }
}

fn tier_content(problems: &mut Problems, meta: &mut TierMeta, content: Option<&str>, tier: Tier) {
    let limit = tier.caps().content_bytes;
    if content.is_some_and(|content| content.len() > limit) {
        problems.add("content", "too_long");
        meta.content_limit = Some(limit);
        ranks::refused(TierRule::Content);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ExpiryInput {
    Default,
    Given(String),
}

fn take_expiry(obj: &mut Obj, internal: bool) -> Option<ExpiryInput> {
    if internal {
        return obj.string("expiry").map(ExpiryInput::Given);
    }
    obj.nullable_string_member("expiry", false)
        .map(|raw| raw.map_or(ExpiryInput::Default, ExpiryInput::Given))
}

fn tier_expiry(
    problems: &mut Problems,
    meta: &mut TierMeta,
    raw: Option<ExpiryInput>,
    tier: Tier,
) -> Option<Expiry> {
    let expiry = match raw? {
        ExpiryInput::Default => tier.caps().default_expiry,
        ExpiryInput::Given(text) => {
            let Ok(expiry) = Expiry::parse(&text) else {
                problems.add("expiry", "unknown_expiry");
                return None;
            };
            expiry
        }
    };
    if !ranks::offered(tier, expiry) {
        problems.add("expiry", "rank_required");
        meta.expiry = Some(tier);
        ranks::refused(TierRule::Expiry);
    }
    Some(expiry)
}

type VaultMember = Option<Option<String>>;

fn take_vault_entry(obj: &mut Obj, internal: bool) -> VaultMember {
    if internal {
        obj.nullable_string_member("vault_entry", false)
    } else {
        Some(None)
    }
}

fn parse_create(
    mut obj: Obj,
    ctx: &Ctx,
    tier: Tier,
) -> Result<(CreateInput, Option<IdempotencyKey>), ApiError> {
    let internal = ctx.surface == Surface::Internal;
    let title = obj.string("title");
    let content = obj.string("content");
    let syntax = obj.string("syntax");
    let display = take_display(&mut obj, internal);
    let expiry = take_expiry(&mut obj, internal);
    let visibility = obj.string("visibility");
    let burn_after_read = obj.boolean("burn_after_read");
    let password = obj.nullable_string_member("password", false);
    let encrypted = obj.boolean("encrypted");
    let vault_entry = take_vault_entry(&mut obj, internal);
    let extras = take_extras(&mut obj, internal, encrypted);
    let comments_enabled = obj.boolean("comments_enabled");
    let pow = obj.nullable_object("pow");
    let max_views = obj.nullable_integer_member("max_views", internal);
    let fork_of = obj.nullable_object_member("fork_of", internal);
    let e2e_member = obj.nullable_map_member("e2e", internal);
    let member_key = internal
        .then(|| obj.nullable_string("idempotency_key"))
        .flatten();
    let mut problems = obj.finish();
    let mut meta = TierMeta::default();
    let title = problems.clean(title, "title", validate::title);
    tier_content(&mut problems, &mut meta, content.as_deref(), tier);
    let syntax = problems.parse(syntax, "syntax", "unknown_syntax", SyntaxChoice::parse);
    let planned = plan_display(&mut problems, display, syntax.as_ref(), encrypted);
    let expiry = tier_expiry(&mut problems, &mut meta, expiry, tier);
    let visibility = parse_visibility(&mut problems, visibility, ctx);
    let max_views = max_views.map(|raw| parse_max_views(raw, burn_after_read, &mut problems));
    let protection = (visibility, burn_after_read, max_views.flatten(), encrypted);
    let (photos, crew) = finish_extras(&mut problems, extras, content.as_deref(), protection);
    require_encryption(
        &mut problems,
        password.as_ref().and_then(Option::as_ref),
        protection,
    );
    let vault_entry = vault_entry.map(|raw| parse_vault_entry(&mut problems, raw, ctx, encrypted));
    let fork_of = fork_of.map(|raw| parse_fork(raw, &mut problems));
    let sealed = Sealed::of(title.as_deref(), syntax.as_ref(), content.as_deref());
    let e2e =
        e2e_member.map(|member| parse_e2e(&mut problems, encrypted, member.as_ref(), &sealed));
    let pow = pow_service::field(pow, &mut problems);
    meta.check(problems)?;
    let key = IdempotencyKey::from_member(member_key.flatten().as_deref())?;
    let (
        Some(title),
        Some(content),
        Some(syntax),
        Some((display, plan)),
        Some(expiry),
        Some(visibility),
        Some(burn_after_read),
        Some(encrypted),
        Some(comments_enabled),
        Some(pow),
        Some(max_views),
        Some(fork_of),
        Some(e2e),
        Some(vault_entry),
    ) = (
        title,
        content,
        syntax,
        planned,
        expiry,
        visibility,
        burn_after_read,
        encrypted,
        comments_enabled,
        pow,
        max_views,
        fork_of,
        e2e,
        vault_entry,
    )
    else {
        return Err(ApiError::validation(FieldErrors::new()));
    };
    Ok((
        CreateInput {
            title,
            content,
            syntax,
            display,
            plan,
            expiry,
            visibility,
            burn_after_read,
            encrypted,
            comments_enabled,
            pow,
            max_views,
            fork_of,
            e2e,
            vault_entry,
            photos,
            crew,
        },
        key,
    ))
}

pub fn needs_pow(ctx: &Ctx, tier: Tier) -> bool {
    match ctx.principal {
        Principal::Anon => true,
        Principal::User(_) => ranks::limits(tier).pow(),
        Principal::Key(_)
        | Principal::Scanner
        | Principal::Pay
        | Principal::Announcer
        | Principal::Directory
        | Principal::Notifier
        | Principal::Cards => false,
    }
}

fn create_class(ctx: &Ctx, tier: Tier, has_pow: bool) -> Class {
    if needs_pow(ctx, tier) && !has_pow {
        Class::PasteCreateNopow
    } else {
        Class::PasteCreate
    }
}

pub async fn create(
    st: &AppState,
    ctx: &Ctx,
    body: &[u8],
    header_key: Option<IdempotencyKey>,
) -> Result<Creation, ApiError> {
    ensure_not_banned(st, ctx).await?;
    let tier = writer_tier(st, ctx).await?;
    let parsed = Obj::parse(body);
    let has_pow = parsed.as_ref().is_ok_and(|obj| obj.present("pow"));
    let keyed = header_key.is_some()
        || (ctx.surface == Surface::Internal
            && parsed
                .as_ref()
                .is_ok_and(|obj| obj.present("idempotency_key")));
    let class = create_class(ctx, tier, has_pow);
    if !keyed {
        limit_actor(st, ctx, class).await?;
    }
    let (input, member_key) = parse_create(parsed?, ctx, tier)?;
    let extras = Extras {
        photos: crate::media::admit(st, ctx, input.photos.clone()).await?,
        crew: match &input.crew {
            Some(choice) => Some(
                crate::crews::binding(st, ctx, choice.id, choice.mode, choice.entry.as_deref())
                    .await?,
            ),
            None => None,
        },
    };
    if let Some(key) = header_key.or(member_key) {
        return create_idempotent(st, ctx, (input, extras), (class, tier), &key).await;
    }
    if keyed {
        limit_actor(st, ctx, class).await?;
    }
    let mut prepared = prepare_paste(st, ctx, (input, extras), tier, None).await?;
    let meta = insert(st, &mut prepared.paste, prepared.keep.as_ref()).await?;
    Ok(Creation::Created(Box::new(
        finish_create(st, ctx, meta, prepared.raw_token, prepared.detection).await,
    )))
}

fn staff_only_reader(ctx: &Ctx, source: &PasteMeta) -> bool {
    !ctx.is_owner(source) && ctx.is_staff() && source.visibility == Visibility::Private
}

async fn check_fork(
    st: &AppState,
    ctx: &Ctx,
    fork: &ForkInput,
    input: &CreateInput,
) -> Result<ForkRef, ApiError> {
    let source = pastes::readable(st, ctx, &fork.paste_id).await?;
    if source.status != PasteStatus::Active
        || source.ephemeral()
        || source.purpose.is_some()
        || staff_only_reader(ctx, &source)
    {
        return Err(ApiError::conflict("not_forkable"));
    }
    if fork.revision > source.revision {
        return Err(ApiError::not_found());
    }
    if fork.revision < source.revision {
        let (_, revisions) = traced(st).list_revisions(&source.id).await?;
        match revisions
            .iter()
            .find(|revision| revision.rev == fork.revision)
        {
            None => return Err(ApiError::not_found()),
            Some(revision) if revision.removed.is_some() => {
                return Err(ApiError::gone("revision_removed"));
            }
            Some(_) => {}
        }
    }
    let mut problems = Problems::default();
    if input.visibility.rank() > source.visibility.rank() {
        problems.add("visibility", "fork_visibility_wider");
    }
    if source.encrypted && !input.encrypted {
        problems.add("encrypted", "fork_requires_encryption");
    }
    problems.check()?;
    Ok(ForkRef {
        paste_id: source.id,
        revision: fork.revision,
    })
}

struct Prepared {
    paste: NewPaste,
    raw_token: Option<[u8; 32]>,
    detection: Option<Detection>,
    keep: Option<(UserId, Vec<u8>)>,
}

struct Resolved {
    syntax: String,
    detected: bool,
    detection: Option<Detection>,
    intel: Option<IntelRow>,
    search_config: SearchConfig,
}

async fn resolve(st: &AppState, input: &CreateInput, cached: Option<IntelRow>) -> Resolved {
    if input.encrypted {
        return Resolved {
            syntax: TEXT.to_owned(),
            detected: false,
            detection: None,
            intel: None,
            search_config: SearchConfig::Simple,
        };
    }
    let (intel, search_config) =
        match intel::summarize(st, Source::Create, &input.title, &input.content, cached).await {
            Summarized::Ready(analysis) => (Some(analysis.row), analysis.search_config),
            Summarized::Deferred => (None, SearchConfig::Simple),
        };
    let (syntax, detected, detection) = match &input.plan {
        SyntaxPlan::Engine => {
            let (syntax, detected) = intel::syntax_of(intel.as_ref());
            (syntax, detected, None)
        }
        SyntaxPlan::Text | SyntaxPlan::Keep => (TEXT.to_owned(), false, None),
        SyntaxPlan::Chosen(id) => (id.clone(), false, None),
        SyntaxPlan::Detect => {
            let found = detect::run(st, &input.title, Arc::from(input.content.as_str())).await;
            (found.syntax.to_owned(), found.detected(), Some(found))
        }
    };
    Resolved {
        syntax,
        detected,
        detection,
        intel,
        search_config,
    }
}

async fn prepare_paste(
    st: &AppState,
    ctx: &Ctx,
    (input, extras): (CreateInput, Extras),
    tier: Tier,
    within: Option<&mut IdempotentTx>,
) -> Result<Prepared, ApiError> {
    if needs_pow(ctx, tier)
        && let Some(solution) = &input.pow
    {
        pow_service::consume(st, ctx, Scope::Paste, solution).await?;
    }
    let exact = BlobHash::of(input.content.as_bytes());
    let mut within = within;
    let blocked = match within.as_deref_mut() {
        Some(tx) => tx.is_blocked(HashKind::Exact, &exact).await?,
        None => traced(st).is_blocked(HashKind::Exact, &exact).await?,
    };
    if blocked {
        metrics::counter!("doxland_core_blocked_creates_total").increment(1);
        return Err(ApiError::blocked_content());
    }
    let forked_from = match &input.fork_of {
        Some(fork) => Some(check_fork(st, ctx, fork, &input).await?),
        None => None,
    };
    let cached = match (input.encrypted, intel::lookup_hash(&input.content), within) {
        (false, Some(hash), Some(tx)) => tx
            .blob_intel(&hash, doxland_intel::ENGINE)
            .await
            .ok()
            .flatten(),
        (false, Some(_), None) => intel::cached_row(st, &input.content).await,
        _ => None,
    };
    let resolved = resolve(st, &input, cached).await;
    let owner = ctx.owner();
    let keep = input
        .vault_entry
        .zip(ctx.user_id())
        .map(|(entry, user)| (user, entry));
    let raw_token = owner.is_none().then(random_bytes::<32>);
    let ephemeral = input.burn_after_read || input.max_views.is_some();
    let searchable = input.visibility == Visibility::Public && !input.encrypted && !ephemeral;
    let paste = NewPaste {
        id: PasteId::generate(),
        owner,
        title: input.title,
        syntax: resolved.syntax,
        display: input.display,
        intel: resolved.intel,
        search_config: resolved.search_config,
        visibility: input.visibility,
        expires_at: input.expiry.expires_at(now()),
        burn_after_read: input.burn_after_read,
        encrypted: input.encrypted,
        comments_enabled: input.comments_enabled && !ephemeral,
        content: input.content,
        delete_token_hash: raw_token.as_ref().map(|raw| {
            tokens::hash_token(
                &st.secrets.delete_token_pepper,
                &tokens::delete_token_of(raw),
            )
        }),
        creator_ip_hash: ctx.ip,
        creator_ip: ctx.origin.as_ref().map(|origin| origin.subject.clone()),
        creator_api_key: ctx.api_key(),
        searchable,
        syntax_detected: resolved.detected,
        forked_from,
        max_views: input.max_views,
        e2e: input.e2e,
        photos: extras.photos,
        crew: extras.crew,
    };
    Ok(Prepared {
        paste,
        raw_token,
        detection: resolved.detection,
        keep,
    })
}

async fn finish_create(
    st: &AppState,
    ctx: &Ctx,
    meta: PasteMeta,
    raw_token: Option<[u8; 32]>,
    detection: Option<Detection>,
) -> Created {
    if ctx.is_anonymous() {
        pow_service::note_anonymous_create(st).await;
    }
    metrics::counter!(
        "doxland_core_pastes_created_total",
        "actor" => ctx.actor_label(),
        "visibility" => meta.visibility.as_str(),
        "encrypted" => if meta.encrypted { "true" } else { "false" }
    )
    .increment(1);
    if let Some(fork) = &meta.forked_from {
        metrics::counter!("doxland_core_forks_total").increment(1);
        if !meta.encrypted {
            fork_photos(st, ctx, &fork.paste_id, &meta.id).await;
        }
    }
    if let Some(kind) = meta.kind {
        intel::assigned(kind);
    }
    Created {
        meta,
        delete_token: raw_token.as_ref().map(tokens::delete_token_of),
        detection,
    }
}

async fn fork_photos(st: &AppState, ctx: &Ctx, source: &PasteId, fork: &PasteId) {
    if let Err(error) = crate::media::copy_public_photos(st, ctx, source, fork).await {
        metrics::counter!("doxland_core_photos_total", "world" => "public", "outcome" => "failed")
            .increment(1);
        tracing::warn!(
            kind = "fork_photos",
            code = error.code(),
            "the public photos of the source were not copied into the fork"
        );
    }
}

fn exhausted() -> ApiError {
    tracing::error!(
        kind = "id_exhausted",
        "paste id collisions exhausted the retries"
    );
    ApiError::internal()
}

fn insert_error(error: StoreError) -> ApiError {
    match error {
        StoreError::Invalid(InvalidValue("visibility")) => {
            ApiError::field("visibility", "fork_visibility_wider")
        }
        StoreError::Invalid(InvalidValue("encrypted")) => {
            ApiError::field("encrypted", "fork_requires_encryption")
        }
        other => other.into(),
    }
}

async fn insert(
    st: &AppState,
    paste: &mut NewPaste,
    keep: Option<&(UserId, Vec<u8>)>,
) -> Result<PasteMeta, ApiError> {
    let store = traced(st);
    for _ in 0..CREATE_ATTEMPTS {
        let created = match keep {
            Some((owner, entry)) => store.create_paste_keeping(paste, *owner, entry).await,
            None => store.create_paste(paste).await,
        };
        match created {
            Err(StoreError::Conflict("id")) => paste.id = PasteId::generate(),
            other => return other.map_err(insert_error),
        }
    }
    Err(exhausted())
}

async fn insert_within(
    tx: &mut IdempotentTx,
    paste: &mut NewPaste,
    keep: Option<&(UserId, Vec<u8>)>,
) -> Result<PasteMeta, ApiError> {
    for _ in 0..CREATE_ATTEMPTS {
        let created = tx
            .create_paste_keeping(paste, keep.map(|(owner, entry)| (*owner, entry.as_slice())))
            .await;
        match created {
            Err(StoreError::Conflict("id")) => paste.id = PasteId::generate(),
            other => return other.map_err(insert_error),
        }
    }
    Err(exhausted())
}

async fn stored_response(
    st: &AppState,
    ctx: &Ctx,
    meta: &PasteMeta,
    detection: Option<&Detection>,
) -> Value {
    let mut map = Map::new();
    map.insert("paste".to_owned(), paste_value(st, ctx, meta).await);
    map.insert(
        "detection".to_owned(),
        detection.map_or(Value::Null, |found| {
            serde_json::to_value(DetectionOut::new(found)).unwrap_or(Value::Null)
        }),
    );
    Value::Object(map)
}

async fn replay_token(
    st: &AppState,
    record: &IdempotencyRecord,
    key: &IdempotencyKey,
    scope: &str,
) -> Result<Option<String>, ApiError> {
    let Some(boxed) = record.token_box else {
        return Ok(None);
    };
    let raw = idempotency::unbox_token(&boxed, key, scope);
    let token = Zeroizing::new(tokens::delete_token_of(&raw));
    let stored = match traced(st).get_paste_secrets(&record.paste_id).await {
        Ok(secrets) => secrets.delete_token_hash,
        Err(StoreError::NotFound) => None,
        Err(error) => return Err(error.into()),
    };
    let valid = stored.is_some_and(|stored| {
        tokens::token_matches(&st.secrets.delete_token_pepper, &token, &stored)
    });
    if valid {
        Ok(Some(token.to_string()))
    } else {
        tracing::warn!(
            kind = "idempotency_token_unverified",
            "replayed delete token did not verify"
        );
        Ok(None)
    }
}

async fn create_idempotent(
    st: &AppState,
    ctx: &Ctx,
    (input, extras): (CreateInput, Extras),
    (class, tier): (Class, Tier),
    key: &IdempotencyKey,
) -> Result<Creation, ApiError> {
    let scope = idempotency::scope_of(ctx).ok_or_else(ApiError::forbidden)?;
    let key_hash = idempotency::key_hash(&scope, key);
    let ids = st.store.keys().core_ids().await?;
    let fingerprint = input.fingerprint(&ids);
    let mut tx = match traced(st).begin_idempotent(&scope, &key_hash).await {
        Ok(tx) => tx,
        Err(StoreError::Conflict("idempotency_in_progress")) => {
            idempotency::record("in_progress");
            return Err(ApiError::idempotency_in_progress());
        }
        Err(error) => return Err(error.into()),
    };
    if let Some(existing) = tx.existing().await? {
        drop(tx);
        if !ct_eq(&existing.fingerprint, &fingerprint)
            || !idempotency::surface_matches(&existing.response, ctx.surface)
        {
            idempotency::record("mismatch");
            return Err(ApiError::idempotency_key_mismatch());
        }
        limit_actor(st, ctx, Class::PasteRead).await?;
        let delete_token = replay_token(st, &existing, key, &scope).await?;
        idempotency::record("replayed");
        return Ok(Creation::Replayed {
            response: idempotency::rebase(existing.response, st.base_url(ctx)),
            delete_token,
        });
    }
    limit_actor(st, ctx, class).await?;
    let mut prepared = prepare_paste(st, ctx, (input, extras), tier, Some(&mut tx)).await?;
    let meta = insert_within(&mut tx, &mut prepared.paste, prepared.keep.as_ref()).await?;
    let record = NewIdempotency {
        fingerprint,
        paste_id: meta.id.clone(),
        response: stored_response(st, ctx, &meta, prepared.detection.as_ref()).await,
        token_box: prepared
            .raw_token
            .as_ref()
            .map(|raw| idempotency::box_token(raw, key, &scope)),
    };
    tx.commit(&record).await?;
    idempotency::record("created");
    Ok(Creation::Created(Box::new(
        finish_create(st, ctx, meta, prepared.raw_token, prepared.detection).await,
    )))
}

#[cfg(test)]
mod tests {
    use doxland_store::{IpHash, Role, UserId, Username};
    use uuid::Uuid;

    use super::*;
    use crate::principal::{Principal, RateSlot, UserPrincipal};

    fn ctx(principal: Principal, surface: Surface) -> Ctx {
        Ctx {
            principal,
            ip: Some(IpHash([3; 16])),
            origin: None,
            onion: false,
            surface,
            rate: RateSlot::default(),
            page: None,
        }
    }

    fn user() -> Principal {
        Principal::User(UserPrincipal {
            id: UserId(Uuid::nil()),
            name: Username::parse("someone").unwrap(),
            role: Role::User,
        })
    }

    fn body(extra: &str) -> String {
        format!(
            r#"{{"title":"t","content":"c","syntax":"text","expiry":"1w","visibility":"public","burn_after_read":false,"password":null,"encrypted":false,"comments_enabled":true,"pow":null{extra}}}"#
        )
    }

    const ROUND3: &str = r#","max_views":null,"fork_of":null,"e2e":null,"display":"auto""#;

    fn parse(
        extra: &str,
        surface: Surface,
    ) -> Result<(CreateInput, Option<IdempotencyKey>), ApiError> {
        parse_create(
            Obj::parse(body(extra).as_bytes()).unwrap(),
            &ctx(Principal::Anon, surface),
            Tier::Guest,
        )
    }

    fn fields(error: &ApiError) -> String {
        format!("{error:?}")
    }

    #[test]
    fn creates_without_proof_use_the_strict_class_below_the_paid_ranks() {
        let anon = ctx(Principal::Anon, Surface::Internal);
        let user = ctx(user(), Surface::Internal);
        assert_eq!(
            create_class(&anon, Tier::Guest, false),
            Class::PasteCreateNopow
        );
        assert_eq!(create_class(&anon, Tier::Guest, true), Class::PasteCreate);
        assert_eq!(
            create_class(&user, Tier::User, false),
            Class::PasteCreateNopow
        );
        assert_eq!(create_class(&user, Tier::User, true), Class::PasteCreate);
        for paid in [Tier::Rich, Tier::Elite] {
            assert_eq!(create_class(&user, paid, false), Class::PasteCreate);
            assert_eq!(create_class(&user, paid, true), Class::PasteCreate);
            assert!(!needs_pow(&user, paid));
        }
        assert!(needs_pow(&anon, Tier::Guest) && needs_pow(&user, Tier::User));
        let key = ctx(
            Principal::Key(crate::principal::KeyPrincipal {
                key_id: Uuid::nil(),
                owner: doxland_store::Owner {
                    id: UserId(Uuid::nil()),
                    name: Username::parse("someone").unwrap(),
                },
            }),
            Surface::Public,
        );
        assert!(!needs_pow(&key, Tier::User));
        assert_eq!(create_class(&key, Tier::User, false), Class::PasteCreate);
    }

    fn tiered(raw: &str, tier: Tier, surface: Surface) -> Result<CreateInput, ApiError> {
        parse_create(
            Obj::parse(raw.as_bytes()).unwrap(),
            &ctx(user(), surface),
            tier,
        )
        .map(|(input, _)| input)
    }

    async fn envelope(error: ApiError) -> serde_json::Value {
        use axum::response::IntoResponse;
        use http_body_util::BodyExt;
        let bytes = error
            .into_response()
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn expiry_values_follow_the_tier() {
        let never = body("").replace(r#""expiry":"1w""#, r#""expiry":"never""#);
        for tier in [Tier::Guest, Tier::User] {
            let refused = envelope(tiered(&never, tier, Surface::Public).err().unwrap()).await;
            assert_eq!(
                refused["error"]["fields"]["expiry"],
                serde_json::json!(["rank_required"])
            );
            assert_eq!(
                refused["error"]["fields_meta"]["expiry"]["allowed"],
                serde_json::json!(ranks::allowed_expiries(tier))
            );
        }
        for tier in [Tier::Rich, Tier::Elite] {
            assert_eq!(
                tiered(&never, tier, Surface::Public).unwrap().expiry,
                Expiry::Never
            );
        }
        let year = body("").replace(r#""expiry":"1w""#, r#""expiry":"1y""#);
        assert!(tiered(&year, Tier::Guest, Surface::Public).is_err());
        assert_eq!(
            tiered(&year, Tier::User, Surface::Public).unwrap().expiry,
            Expiry::OneYear
        );
        let absent = body("").replace(r#""expiry":"1w","#, "");
        for (tier, expected) in [
            (Tier::Guest, Expiry::OneMonth),
            (Tier::User, Expiry::OneYear),
            (Tier::Rich, Expiry::Never),
            (Tier::Elite, Expiry::Never),
        ] {
            assert_eq!(
                tiered(&absent, tier, Surface::Public).unwrap().expiry,
                expected
            );
        }
        let null = body("").replace(r#""expiry":"1w""#, r#""expiry":null"#);
        assert_eq!(
            tiered(&null, Tier::User, Surface::Public).unwrap().expiry,
            Expiry::OneYear
        );
        let internal = format!(r#"{ROUND3},"idempotency_key":null"#);
        let missing = body(&internal).replace(r#""expiry":"1w","#, "");
        assert!(tiered(&missing, Tier::Elite, Surface::Internal).is_err());
        let null_internal = body(&internal).replace(r#""expiry":"1w""#, r#""expiry":null"#);
        assert!(tiered(&null_internal, Tier::Elite, Surface::Internal).is_err());
    }

    #[tokio::test]
    async fn content_above_the_tier_cap_is_too_long_with_the_limit() {
        for tier in [Tier::Guest, Tier::User, Tier::Rich] {
            let cap = tier.caps().content_bytes;
            let fits = body("").replace(
                r#""content":"c""#,
                &format!(r#""content":"{}""#, "c".repeat(cap)),
            );
            assert!(tiered(&fits, tier, Surface::Public).is_ok());
            let over = body("").replace(
                r#""content":"c""#,
                &format!(r#""content":"{}""#, "c".repeat(cap + 1)),
            );
            let refused = envelope(tiered(&over, tier, Surface::Public).err().unwrap()).await;
            assert_eq!(
                refused["error"]["fields"]["content"],
                serde_json::json!(["too_long"])
            );
            assert_eq!(refused["error"]["fields_meta"]["content"]["limit"], cap);
            assert!(refused["error"]["fields_meta"].get("expiry").is_none());
        }
        let both = body("")
            .replace(
                r#""content":"c""#,
                &format!(r#""content":"{}""#, "c".repeat(524_289)),
            )
            .replace(r#""expiry":"1w""#, r#""expiry":"never""#);
        let refused = envelope(tiered(&both, Tier::Guest, Surface::Public).err().unwrap()).await;
        assert_eq!(refused["error"]["fields_meta"]["content"]["limit"], 524_288);
        assert!(refused["error"]["fields_meta"]["expiry"]["allowed"].is_array());
        let plain = envelope(
            tiered(&body(r#","max_views":0"#), Tier::Guest, Surface::Public)
                .err()
                .unwrap(),
        )
        .await;
        assert_eq!(
            plain["error"]["fields"]["max_views"],
            serde_json::json!(["invalid"])
        );
        assert!(plain["error"].get("fields_meta").is_none());
    }

    #[test]
    fn internal_bodies_need_every_member_and_public_ones_only_the_old_ones() {
        let keyed = format!(r#"{ROUND3},"idempotency_key":"form-0123456789abcdef""#);
        let (_, key) = parse(&keyed, Surface::Internal).unwrap();
        assert!(key.is_some());
        let (_, key) = parse(
            &format!(r#"{ROUND3},"idempotency_key":null"#),
            Surface::Internal,
        )
        .unwrap();
        assert!(key.is_none());
        let missing = parse(r#","idempotency_key":null"#, Surface::Internal)
            .err()
            .unwrap();
        assert!(fields(&missing).contains("max_views"));
        assert_eq!(missing.code(), "validation_failed");
        assert!(parse("", Surface::Public).is_ok());
        let rejected = parse(
            r#","idempotency_key":"form-0123456789abcdef""#,
            Surface::Public,
        );
        assert_eq!(rejected.err().unwrap().code(), "validation_failed");
    }

    #[test]
    fn the_password_member_may_be_left_out_but_never_carries_a_password() {
        for surface in [Surface::Internal, Surface::Public] {
            let extra = if surface == Surface::Internal {
                format!(r#"{ROUND3},"idempotency_key":null"#)
            } else {
                String::new()
            };
            let extra = extra.as_str();
            let without = body(extra).replace(r#""password":null,"#, "");
            let accepted = parse_create(
                Obj::parse(without.as_bytes()).unwrap(),
                &ctx(Principal::Anon, surface),
                Tier::Guest,
            );
            assert!(accepted.is_ok(), "{surface:?}");
            let with = body(extra).replace(r#""password":null"#, r#""password":"hunter2""#);
            let refused = parse_create(
                Obj::parse(with.as_bytes()).unwrap(),
                &ctx(Principal::Anon, surface),
                Tier::Guest,
            )
            .err()
            .unwrap();
            assert!(fields(&refused).contains("e2e_required"), "{surface:?}");
        }
    }

    #[test]
    fn view_limits_are_bounded_and_exclusive_with_burn() {
        let plain = parse(r#","max_views":3"#, Surface::Public).err().unwrap();
        assert!(fields(&plain).contains("e2e_required"));
        for bad in [
            r#","max_views":0"#,
            r#","max_views":1001"#,
            r#","max_views":2.5"#,
            r#","max_views":"3""#,
        ] {
            let error = parse(bad, Surface::Public).err().unwrap();
            assert!(fields(&error).contains("max_views"), "{bad}");
        }
        let both = body(r#","max_views":2"#)
            .replace(r#""burn_after_read":false"#, r#""burn_after_read":true"#);
        let error = parse_create(
            Obj::parse(both.as_bytes()).unwrap(),
            &ctx(Principal::Anon, Surface::Public),
            Tier::Guest,
        )
        .err()
        .unwrap();
        assert!(fields(&error).contains("conflicts_burn"));
    }

    #[test]
    fn fork_references_are_strict() {
        let (input, _) = parse(
            r#","fork_of":{"paste_id":"Ab3dE5gH9jK1","revision":2,"unlock_token":null}"#,
            Surface::Public,
        )
        .unwrap();
        assert_eq!(input.fork_of.unwrap().revision, 2);
        for bad in [
            r#","fork_of":{"paste_id":"short","revision":2,"unlock_token":null}"#,
            r#","fork_of":{"paste_id":"Ab3dE5gH9jK1","revision":0,"unlock_token":null}"#,
            r#","fork_of":{"paste_id":"Ab3dE5gH9jK1","revision":101,"unlock_token":null}"#,
            r#","fork_of":{"paste_id":"Ab3dE5gH9jK1","revision":1,"unlock_token":null,"extra":1}"#,
            r#","fork_of":{"paste_id":"Ab3dE5gH9jK1","revision":2,"unlock_token":"t0k3n"}"#,
            r#","fork_of":"Ab3dE5gH9jK1""#,
        ] {
            let error = parse(bad, Surface::Public).err().unwrap();
            assert!(fields(&error).contains("fork_of"), "{bad}");
        }
        let (input, _) = parse(
            r#","max_views":null,"e2e":null,"display":"auto","idempotency_key":null,"fork_of":{"paste_id":"Ab3dE5gH9jK1","revision":2}"#,
            Surface::Internal,
        )
        .unwrap();
        assert_eq!(input.fork_of.unwrap().revision, 2);
    }

    #[test]
    fn auto_syntax_is_accepted_and_e2e_is_refused_on_plain_pastes() {
        let auto = body("").replace(r#""syntax":"text""#, r#""syntax":"auto""#);
        let (input, _) = parse_create(
            Obj::parse(auto.as_bytes()).unwrap(),
            &ctx(Principal::Anon, Surface::Public),
            Tier::Guest,
        )
        .unwrap();
        assert_eq!(input.syntax, SyntaxChoice::Auto);
        let error = parse(r#","e2e":{"v":2}"#, Surface::Public).err().unwrap();
        assert!(fields(&error).contains("e2e"));
    }

    #[test]
    fn encrypted_pastes_need_a_v2_envelope_and_an_empty_title() {
        let encrypted = body("")
            .replace(r#""encrypted":false"#, r#""encrypted":true"#)
            .replace(r#""content":"c""#, r#""content":"{\"v\":1}""#);
        let error = parse_create(
            Obj::parse(encrypted.as_bytes()).unwrap(),
            &ctx(Principal::Anon, Surface::Public),
            Tier::Guest,
        )
        .err()
        .unwrap();
        let text = fields(&error);
        assert!(
            text.contains("envelope_version") || text.contains("invalid_envelope"),
            "{text}"
        );
        assert!(text.contains("encrypted_title_sealed"), "{text}");
    }

    #[test]
    fn display_is_required_internally_and_implied_publicly() {
        let missing = parse(
            r#","max_views":null,"fork_of":null,"e2e":null,"idempotency_key":null"#,
            Surface::Internal,
        )
        .err()
        .unwrap();
        assert!(fields(&missing).contains("display"));
        let null = parse(
            r#","max_views":null,"fork_of":null,"e2e":null,"display":null,"idempotency_key":null"#,
            Surface::Internal,
        )
        .err()
        .unwrap();
        assert!(fields(&null).contains("\"display\": [\"required\"]"));
        let (input, _) = parse("", Surface::Public).unwrap();
        assert_eq!(
            (input.display, input.plan),
            (Display::Auto, SyntaxPlan::Engine)
        );
        let python = body("").replace(r#""syntax":"text""#, r#""syntax":"python""#);
        let (input, _) = parse_create(
            Obj::parse(python.as_bytes()).unwrap(),
            &ctx(Principal::Anon, Surface::Public),
            Tier::Guest,
        )
        .unwrap();
        assert_eq!(
            (input.display, input.plan),
            (Display::Code, SyntaxPlan::Chosen("python".to_owned()))
        );
        let (input, _) = parse(r#","display":"text""#, Surface::Public).unwrap();
        assert_eq!(
            (input.display, input.plan),
            (Display::Text, SyntaxPlan::Text)
        );
        let unknown = parse(r#","display":"html""#, Surface::Public)
            .err()
            .unwrap();
        assert!(fields(&unknown).contains("unknown_display"));
        let conflict = python.replace(r#""pow":null"#, r#""pow":null,"display":"text""#);
        let error = parse_create(
            Obj::parse(conflict.as_bytes()).unwrap(),
            &ctx(Principal::Anon, Surface::Public),
            Tier::Guest,
        )
        .err()
        .unwrap();
        assert!(fields(&error).contains("conflicts_display"));
        let sealed =
            body(r#","display":"code""#).replace(r#""encrypted":false"#, r#""encrypted":true"#);
        let error = parse_create(
            Obj::parse(sealed.as_bytes()).unwrap(),
            &ctx(Principal::Anon, Surface::Public),
            Tier::Guest,
        )
        .err()
        .unwrap();
        assert!(fields(&error).contains("encrypted_requires_auto"));
    }

    #[test]
    fn syntax_choices_round_trip() {
        assert_eq!(SyntaxChoice::parse("auto"), Some(SyntaxChoice::Auto));
        assert_eq!(SyntaxChoice::parse("rust").unwrap().as_str(), "rust");
        assert!(SyntaxChoice::parse("nope").is_none());
        assert!(SyntaxChoice::Auto.plain_text());
        assert!(!SyntaxChoice::parse("rust").unwrap().plain_text());
        assert_eq!(parse_revision_number(1), Some(1));
        assert_eq!(parse_revision_number(100), Some(100));
        assert_eq!(parse_revision_number(0), None);
        assert_eq!(parse_revision_number(i64::MAX), None);
    }
}
