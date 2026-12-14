use std::{sync::Arc, time::Duration};

use phoenix_api::rest::search::{
    Gif, GifFormat, HasFilter, SearchOutcome, SearchQuery, SearchSort, Sticker,
};

use super::{Inner, Session, api_err, convert, sf};
use phoenix_backend::backend::AppEvent;
use phoenix_backend::backend::BackendError;
use phoenix_media::StickerFormat;
use phoenix_model::Id;
use phoenix_backend::types::pickers::GifCategoryTile;
use phoenix_backend::types::pickers::GifHome;
use phoenix_backend::types::pickers::GifItem;
use phoenix_backend::types::pickers::GuildEmoji;
use phoenix_backend::types::pickers::StickerData;
use phoenix_backend::types::pickers::StickerPackData;
use phoenix_backend::types::search::SearchPage;
use phoenix_backend::types::search::SearchRequest;
use phoenix_backend::types::search::SortOrder;

pub(super) fn guild_emojis(s: &Session, guild: Id) -> Vec<GuildEmoji> {
    let Some(g) = s.cache.guild(sf(guild)) else { return Vec::new() };
    let my_roles = s.cache.current_user().and_then(|u| s.cache.member(sf(guild), u.id)).map(|m| m.roles.clone());
    g.emojis
        .iter()
        .filter(|e| usable(&e.roles, my_roles.as_deref()))
        .filter_map(|e| {
            Some(GuildEmoji {
                id: convert::id(e.id?),
                name: e.name.clone()?.into(),
                animated: e.animated,
                guild,
                available: e.available,
            })
        })
        .collect()
}

fn usable<R: PartialEq>(required: &[R], mine: Option<&[R]>) -> bool {
    required.is_empty() || mine.is_some_and(|m| m.iter().any(|r| required.contains(r)))
}

fn sticker_format(n: u8) -> StickerFormat {
    match n {
        2 => StickerFormat::Apng,
        3 => StickerFormat::Lottie,
        4 => StickerFormat::Gif,
        _ => StickerFormat::Png,
    }
}

fn sticker(st: &Sticker) -> StickerData {
    StickerData {
        id: convert::id(st.id),
        name: st.name.clone().into(),
        description: st.description.clone().unwrap_or_default().into(),
        tags: st.tags.clone().into(),
        format: sticker_format(st.format_type),
        guild: st.guild_id.map(convert::id),
    }
}

pub(super) fn guild_stickers(s: &Session, guild: Id) -> Vec<StickerData> {
    let Some(g) = s.cache.guild(sf(guild)) else { return Vec::new() };
    g.stickers
        .iter()
        .filter_map(|v| serde_json::from_value::<Sticker>(v.clone()).ok())
        .filter(|st| st.available)
        .map(|st| sticker(&st))
        .collect()
}

pub(super) async fn sticker_packs(s: Arc<Session>) -> Result<Vec<StickerPackData>, BackendError> {
    let locale = s.rest.properties().system_locale.clone();
    let packs = s.rest.get_sticker_packs(&locale).await.map_err(api_err)?;
    Ok(packs
        .iter()
        .map(|p| StickerPackData {
            id: convert::id(p.id),
            name: p.name.clone().into(),
            stickers: p.stickers.iter().map(sticker).collect(),
        })
        .collect())
}

fn is_video_url(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("mp4") || ext.eq_ignore_ascii_case("webm"))
}

fn gif_preview_url(src: &str) -> gpui::SharedString {
    let normalized;
    let src = if let Some(rest) = src.strip_prefix("//") {
        normalized = format!("https://{rest}");
        normalized.as_str()
    } else {
        src
    };
    if phoenix_media::is_animated(src) {
        src.to_owned().into()
    } else if let Some(u) = phoenix_media::gifv_animated(src, 200.) {
        u
    } else if is_video_url(src) {
        let poster = phoenix_media::video_poster(src, 240, 110);
        if poster.as_ref() != src {
            poster
        } else {
            tracing::debug!(src = %src, "dropped unconvertible video gif preview");
            gpui::SharedString::default()
        }
    } else {
        src.to_owned().into()
    }
}

fn gif(g: &Gif) -> GifItem {
    let preview = if phoenix_media::is_animated(&g.src) {
        g.src.clone().into()
    } else if !g.gif_src.is_empty() && !is_video_url(&g.gif_src) {
        g.gif_src.clone().into()
    } else {
        let p = gif_preview_url(&g.src);
        if !p.is_empty() {
            p
        } else if !g.preview.is_empty() {
            gif_preview_url(&g.preview)
        } else {
            gpui::SharedString::default()
        }
    };
    GifItem { url: g.url.clone().into(), preview, width: g.width, height: g.height }
}

const PREVIEW: GifFormat = GifFormat::TinyGif;

pub(super) async fn gif_trending(s: Arc<Session>) -> Result<GifHome, BackendError> {
    let locale = s.rest.properties().system_locale.clone();
    let t = s.rest.gif_trending(&locale, PREVIEW).await.map_err(api_err)?;
    Ok(GifHome {
        trending_preview: t.gifs.first().map(|g| gif(g).preview),
        categories: t
            .categories
            .iter()
            .map(|c| GifCategoryTile { name: c.name.clone().into(), preview: gif_preview_url(&c.src) })
            .collect(),
    })
}

pub(super) async fn frecency(s: Arc<Session>) -> Result<phoenix_backend::types::pickers::Frecency, BackendError> {
    let (f, order) = s.rest.get_frecency_settings_ordered().await.map_err(api_err)?;
    let now = chrono::Utc::now().timestamp_millis();
    let now_s = now / 1000;
    let raw_favs = f.favorite_gifs();
    let stale_urls: Vec<String> = raw_favs
        .iter()
        .map(|(_, g)| g.src.as_str())
        .filter(|u| {
            (u.starts_with("https://cdn.discordapp.com/attachments/") || u.starts_with("https://media.discordapp.net/attachments/"))
                && phoenix_media::attachment_link_stale(u, now_s)
        })
        .map(str::to_owned)
        .collect();
    let mut refreshed = std::collections::HashMap::new();
    for chunk in stale_urls.chunks(50) {
        let refs: Vec<&str> = chunk.iter().map(String::as_str).collect();
        if let Ok(list) = s.rest.refresh_attachment_urls(&refs).await {
            for r in list {
                refreshed.insert(r.original, r.refreshed);
            }
        }
    }
    Ok(phoenix_backend::types::pickers::Frecency {
        emojis: f.emojis_ranked_at(&order, now).into_iter().map(Into::into).collect(),
        reactions: f.reactions_ranked_at(&order, now).into_iter().map(Into::into).collect(),
        favorite_emojis: f.favorite_emoji_keys().into_iter().map(Into::into).collect(),
        favorite_stickers: f.favorite_sticker_ids(),
        stickers: f.stickers_ranked_at(&order, now).into_iter().map(Id).collect(),
        favorite_gifs: raw_favs
            .into_iter()
            .map(|(url, g)| {
                let src = refreshed.get(&g.src).map(String::as_str).unwrap_or(&g.src);
                GifItem { url: url.into(), preview: gif_preview_url(src), width: g.width, height: g.height }
            })
            .collect(),
        applications: f.applications_ranked(),
        favorite_sounds: f.favorite_sounds(),
        played_sounds: f.played_sounds_ranked(),
        commands: f.commands_ranked_at(&order, now),
        places: f.places_at(now),
    })
}

pub(super) async fn gif_trending_gifs(s: Arc<Session>) -> Result<Vec<GifItem>, BackendError> {
    let locale = s.rest.properties().system_locale.clone();
    Ok(s.rest.gif_trending_gifs(&locale, PREVIEW).await.map_err(api_err)?.iter().map(gif).collect())
}

pub(super) async fn gif_search(s: Arc<Session>, q: String) -> Result<Vec<GifItem>, BackendError> {
    let locale = s.rest.properties().system_locale.clone();
    Ok(s.rest.gif_search(&q, &locale, PREVIEW).await.map_err(api_err)?.iter().map(gif).collect())
}

fn sticker_message(
    channel: Id,
    guild: Option<phoenix_api::models::Snowflake>,
    sticker: Id,
    reply: Option<(Id, bool)>,
) -> phoenix_api::rest::CreateMessage {
    let mut msg = phoenix_api::rest::CreateMessage { sticker_ids: vec![sf(sticker)], ..Default::default() };
    if let Some((r, mention)) = reply {
        msg = msg.reply_to(sf(channel), sf(r), mention).in_guild(guild);
    }
    msg
}

pub(super) async fn send_sticker(s: Arc<Session>, channel: Id, sticker: Id, reply: Option<(Id, bool)>) -> Result<(), BackendError> {
    let guild = s.cache.channel(sf(channel)).and_then(|c| c.guild_id);
    let msg = sticker_message(channel, guild, sticker, reply);
    let m = s.rest.send_message(sf(channel), msg).await.map_err(api_err)?;
    s.adapter.lock().mark_read(m.channel_id.0, m.id.0);
    Ok(())
}

pub(super) async fn greet(s: Arc<Session>, channel: Id, guild: Option<Id>, msg: Id, sticker: Id) -> Result<(), BackendError> {
    s.rest.greet(sf(sticker), sf(channel), sf(msg), guild.map(sf)).await.map_err(api_err)?;
    Ok(())
}

pub(super) async fn greet_wave(s: Arc<Session>, channel: Id, sticker: Id) -> Result<(), BackendError> {
    s.rest.greet_wave(sf(channel), sf(sticker)).await.map_err(|e| match e {
        phoenix_api::Error::RateLimited { .. } => BackendError::rate_limited(e),
        e => api_err(e),
    })?;
    Ok(())
}

pub(super) fn query_of(req: &SearchRequest) -> SearchQuery {
    SearchQuery {
        content: req.content.clone(),
        author_ids: req.authors.iter().copied().map(sf).collect(),
        mentions: req.mentions.iter().copied().map(sf).collect(),
        channel_ids: req.channels.iter().copied().map(sf).collect(),
        has: req.has.iter().filter_map(|h| HasFilter::parse(h)).collect(),
        min_id: req.min_id.map(sf),
        max_id: req.max_id.map(sf),
        pinned: req.pinned,
        author_types: req.author_types.clone(),
        attachment_extensions: req.attachment_extensions.clone(),
        attachment_filenames: req.attachment_filenames.clone(),
        link_hostnames: req.link_hostnames.clone(),
        sort: match req.sort {
            SortOrder::Newest => SearchSort::Newest,
            SortOrder::Oldest => SearchSort::Oldest,
            SortOrder::Relevance => SearchSort::Relevance,
        },
        offset: req.offset,
        include_nsfw: true,
    }
}

pub(super) async fn search(inner: Arc<Inner>, s: Arc<Session>, req: SearchRequest) -> Result<SearchPage, BackendError> {
    let q = query_of(&req);
    for _ in 0..4 {
        let out = match (req.guild, req.channel) {
            _ if req.all_dms => s.rest.search_dms_tabs(&q, phoenix_backend::rest::search::PAGE).await,
            (Some(g), _) => s.rest.search_guild_messages(sf(g), &q).await,
            (None, Some(c)) => s.rest.search_channel_messages(sf(c), &q).await,
            (None, None) => return Err(BackendError(phoenix_i18n::t!("search.nothing").to_string())),
        }
        .map_err(api_err)?;
        match out {
            SearchOutcome::Results(r) => {
                let hits: Vec<_> = r.hits().cloned().collect();
                let mut users = Vec::new();
                for m in &hits {
                    convert::message_users(m, &mut users);
                }
                inner.emit(AppEvent::Users(users));
                super::ensure_message_authors(&inner, &s, &hits);
                let threads = r.threads.iter().filter_map(search_thread).collect();
                return Ok(SearchPage { total: r.total_results, messages: hits.iter().map(convert::message).collect(), indexing: None, threads });
            }
            SearchOutcome::Indexing { retry_after } if req.report_indexing => return Ok(SearchPage { indexing: Some(retry_after), ..Default::default() }),
            SearchOutcome::Indexing { retry_after } => tokio::time::sleep(Duration::from_secs_f64(retry_after)).await,
        }
    }
    Err(BackendError(phoenix_i18n::t!("search.indexing").to_string()))
}

fn search_thread(c: &phoenix_api::models::Channel) -> Option<phoenix_model::Channel> {
    c.kind.is_thread().then(|| phoenix_model::Channel {
        id: convert::id(c.id),
        guild: c.guild_id.map(convert::id),
        parent: c.parent_id.map(convert::id),
        name: c.display_name().into(),
        topic: None,
        kind: phoenix_model::ChannelKind::Text,
        position: 0,
        unread: false,
        muted: false,
        mentions: 0,
        voice_users: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::{gif, gif_preview_url, sticker_message, usable};
    use phoenix_api::{models::Snowflake, rest::search::Gif};
    use phoenix_model::Id;

    #[test]
    fn role_locked_emojis_need_one_of_their_roles_like_the_emoji_store() {
        assert!(usable::<u64>(&[], None));
        assert!(!usable(&[7u64], None));
        assert!(!usable(&[7u64], Some(&[1, 2])));
        assert!(usable(&[7u64, 9], Some(&[9])));
    }

    #[test]
    fn sticker_message_attaches_reply_reference_and_mention_setting() {
        let plain = sticker_message(Id(10), Some(Snowflake(99)), Id(42), None);
        assert_eq!(plain.sticker_ids, vec![Snowflake(42)]);
        assert!(plain.message_reference.is_none());
        assert!(plain.allowed_mentions.is_none());

        let with_ping = sticker_message(Id(10), Some(Snowflake(99)), Id(42), Some((Id(77), true)));
        let r1 = with_ping.message_reference.as_ref().unwrap();
        assert_eq!(r1.channel_id, Some(Snowflake(10)));
        assert_eq!(r1.message_id, Some(Snowflake(77)));
        assert_eq!(r1.guild_id, Some(Snowflake(99)));
        assert!(with_ping.allowed_mentions.is_none());

        let silent = sticker_message(Id(10), None, Id(42), Some((Id(77), false)));
        let r2 = silent.message_reference.as_ref().unwrap();
        assert_eq!(r2.message_id, Some(Snowflake(77)));
        assert_eq!(r2.guild_id, None);
        assert_eq!(silent.allowed_mentions.as_ref().unwrap()["replied_user"], serde_json::json!(false));
    }

    #[test]
    fn gif_category_preview_converts_videos_and_suppresses_raw_video_urls() {
        assert_eq!(
            gif_preview_url("https://media.tenor.com/abcdefAAAPo/cat.mp4").as_ref(),
            "https://media.tenor.com/abcdefAAAAM/cat.gif"
        );
        assert_eq!(
            gif_preview_url("https://images-ext-1.discordapp.net/external/h/https/media.tenor.com/abcdefAAAPo/cat.mp4").as_ref(),
            "https://media.tenor.com/abcdefAAAAM/cat.gif"
        );
        assert_eq!(
            gif_preview_url("https://media.tenor.com/abcdefAAAAM/cat.gif").as_ref(),
            "https://media.tenor.com/abcdefAAAAM/cat.gif"
        );
        assert_eq!(
            gif_preview_url("https://images-ext-1.discordapp.net/external/y/https/static.klipy.com/a.webp?animated=true").as_ref(),
            "https://images-ext-1.discordapp.net/external/y/https/static.klipy.com/a.webp?animated=true"
        );
        assert_eq!(
            gif_preview_url("https://media.giphy.com/media/abc123/giphy.mp4").as_ref(),
            "https://media.giphy.com/media/abc123/200w.webp"
        );
        assert_eq!(
            gif_preview_url("https://static.klipy.com/ii/k/4f/0f/x.webp").as_ref(),
            "https://static.klipy.com/ii/k/4f/0f/x.webp"
        );
        assert_eq!(
            gif_preview_url("https://images-ext-1.discordapp.net/external/z/https/static.klipy.com/ii/k/4f/0f/y.mp4").as_ref(),
            "https://images-ext-1.discordapp.net/external/z/https/static.klipy.com/ii/k/4f/0f/y.mp4?width=240&height=110&format=webp"
        );
        assert_eq!(gif_preview_url("https://static.klipy.com/ii/k/4f/0f/y.mp4").as_ref(), "");
        assert_eq!(gif_preview_url("https://cdn.example.com/clip.webm?v=1").as_ref(), "");
        assert_eq!(gif_preview_url("https://cdn.example.com/static.png").as_ref(), "https://cdn.example.com/static.png");
        assert_eq!(
            gif_preview_url("//media.tenor.com/abcdefAAAPo/cat.mp4").as_ref(),
            "https://media.tenor.com/abcdefAAAAM/cat.gif"
        );
        assert_eq!(
            gif_preview_url("https://media1.tenor.com/m/abcdefAAAPo/cat.mp4").as_ref(),
            "https://media.tenor.com/abcdefAAAAM/cat.gif"
        );
        assert_eq!(
            gif_preview_url("https://cdn.discordapp.com/attachments/1/2/clip.mp4?ex=1&is=2&hm=3").as_ref(),
            "https://media.discordapp.net/attachments/1/2/clip.mp4?ex=1&is=2&hm=3&width=240&height=110&format=webp"
        );

        let fallback_gif = gif(&Gif {
            url: "https://klipy.com/gifs/cat".into(),
            src: "https://static.klipy.com/ii/k/4f/0f/y.mp4".into(),
            gif_src: String::new(),
            preview: "https://static.klipy.com/ii/k/4f/0f/y.webp".into(),
            width: 200,
            height: 150,
            ..Default::default()
        });
        assert_eq!(fallback_gif.preview.as_ref(), "https://static.klipy.com/ii/k/4f/0f/y.webp");
    }
}
