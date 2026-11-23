//! News providers, articles, headlines and IB bulletins; see [`Client::news`].

use super::Client;
use super::quote::epoch_time;
use super::route::Route;
use crate::ib::{Error, IB, Result};
use crate::state::Event;
use chrono::{DateTime, NaiveDateTime, Utc};
use ibkit_tws::Incoming;
use ibkit_tws::types::{Contract, NewsProvider, TagValue};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

impl Client {
    /// News: the providers this login can read, articles, historical
    /// headlines and IB's news bulletins.
    pub fn news(&self) -> News<'_> {
        News { ib: &self.ib }
    }
}

/// The body of a news article.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum NewsArticle {
    /// Plain text or HTML.
    Text { text: String },
    /// A binary document, usually a PDF, base64-encoded.
    Binary { base64: String },
}

/// One news headline, historical ([`News::headlines`]) or live
/// ([`News::ticks`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsHeadline {
    pub time: DateTime<Utc>,
    pub provider: String,
    /// Read the article with [`News::article`] and this id.
    pub article_id: String,
    pub headline: String,
    /// More data about the article that a live headline can carry, as TWS
    /// sends it; `None` for historical headlines.
    pub extra_data: Option<String>,
}

/// The kind of an IB news bulletin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BulletinKind {
    Regular,
    /// The exchange cannot be traded now.
    ExchangeUnavailable,
    /// The exchange can be traded again.
    ExchangeAvailable,
}

impl BulletinKind {
    fn from_tws(msg_type: i32) -> Self {
        match msg_type {
            2 => Self::ExchangeUnavailable,
            3 => Self::ExchangeAvailable,
            _ => Self::Regular,
        }
    }
}

/// One IB news bulletin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bulletin {
    pub id: i32,
    pub kind: BulletinKind,
    pub message: String,
    /// The exchange the bulletin is about.
    pub exchange: String,
}

/// News; see [`Client::news`].
#[derive(Clone, Copy, Debug)]
pub struct News<'a> {
    ib: &'a IB,
}

impl News<'_> {
    /// The news providers this login subscribes to.
    pub async fn providers(&self) -> Result<Vec<NewsProvider>> {
        self.ib.req_news_providers().await
    }

    /// The article `article_id` of `provider` (a provider code such as
    /// `BRFG`), from a headline or a news tick. `options` are TWS's
    /// `newsArticleOptions` (IB: "reserved for internal use").
    pub async fn article(
        &self,
        provider: &str,
        article_id: &str,
        options: &[TagValue],
    ) -> Result<NewsArticle> {
        let article = self
            .ib
            .req_news_article(provider, article_id, options)
            .await?;
        // TWS article type: 0 text or HTML, 1 binary (base64).
        Ok(match article.article_type {
            1 => NewsArticle::Binary {
                base64: article.article_text,
            },
            _ => NewsArticle::Text {
                text: article.article_text,
            },
        })
    }

    /// The headlines about the contract `con_id` from `providers`
    /// (provider codes), newest first, at most `max` (TWS allows up to
    /// 300). `start` and `end` go to TWS as its `startDateTime` and
    /// `endDateTime`; `None` sends an empty one. IB documents them as "the
    /// (exclusive) start of the date range in reverse chronological order"
    /// and "the (inclusive) end of the date range in chronological order",
    /// and "if both are set, endDateTime is ignored". `options` are
    /// TWS's `historicalNewsOptions` (IB: "reserved for internal use").
    ///
    /// Times are UTC both ways. IB's material does not settle the zone:
    /// the API reference and the samples give the format
    /// `yyyy-MM-dd HH:mm:ss(.0)` without a zone, and the samples
    /// (`NewsSamplesProto`, `TestJavaClient`'s `HistoricalNewsDlg`) fill it
    /// from the local clock. Only the 1052.01 protobuf comments name a
    /// zone, for other formats: `HistoricalNews.time` "UTC assumed if
    /// timezone not set", and `HistoricalNewsRequest.startDateTime`
    /// "`YYYYMMDD-HH:mm:ss` to assume UTC".
    pub async fn headlines(
        &self,
        con_id: i32,
        providers: &[&str],
        start: Option<DateTime<Utc>>,
        end: Option<DateTime<Utc>>,
        max: i32,
        options: &[TagValue],
    ) -> Result<Vec<NewsHeadline>> {
        // TWS takes "yyyy-MM-dd HH:mm:ss.0" and sends headline times in the
        // same format, with no time zone; see the doc comment for why UTC.
        let time = |t: Option<DateTime<Utc>>| {
            t.map(|t| t.format("%Y-%m-%d %H:%M:%S.0").to_string())
                .unwrap_or_default()
        };
        let news = self
            .ib
            .req_historical_news(
                con_id,
                &providers.join("+"),
                &time(start),
                &time(end),
                max,
                options,
            )
            .await?;
        news.into_iter()
            .map(|n| {
                let time = NaiveDateTime::parse_from_str(&n.time, "%Y-%m-%d %H:%M:%S%.f")
                    .map_err(|e| {
                        Error::Invalid(format!(
                            "TWS sent the headline time {:?}, which is not \"yyyy-MM-dd HH:mm:ss.0\" ({e}); report it to ibkit with the TWS version",
                            n.time
                        ))
                    })?
                    .and_utc();
                Ok(NewsHeadline {
                    time,
                    provider: n.provider_code,
                    article_id: n.article_id,
                    headline: n.headline,
                    extra_data: None,
                })
            })
            .collect()
    }

    /// Stream the live news headlines of `contract` from `provider` (a
    /// provider code from [`News::providers`], such as `BRFG`): TWS's
    /// market data request with generic tick 292 and `mdoff`. For a
    /// provider's broadtape (all its headlines), give its news contract,
    /// for example `Contract { sec_type: "NEWS", symbol: "BRFG:BRFG_ALL",
    /// exchange: "BRFG", .. }`, and no provider. IB's samples name one
    /// provider per request; open one stream per provider. Dropping the
    /// stream cancels the subscription.
    pub fn ticks(&self, contract: &Contract, provider: Option<&str>) -> Result<NewsTickStream> {
        let ticks = match provider {
            Some(p) => format!("mdoff,292:{p}"),
            None => "mdoff,292".into(),
        };
        let contract = contract.clone();
        let route = Route::open(
            self.ib,
            move |c, id| c.req_mkt_data(id, &contract, &ticks, false, false, &[]),
            Some(Box::new(|c, id| c.cancel_mkt_data(id))),
        )?;
        Ok(NewsTickStream { route })
    }

    /// Stream IB's news bulletins (exchange outages and other notices):
    /// [`BulletinStream::next`] gives each new one. With `all`, TWS first
    /// sends the bulletins of today. Dropping the stream cancels the
    /// subscription. A connection has one bulletin subscription, so one
    /// stream can be open at a time.
    pub fn bulletins(&self, all: bool) -> Result<BulletinStream> {
        {
            let mut state = self.ib.state();
            if state.bulletins_open {
                return Err(Error::Invalid(
                    "a bulletin stream is already open on this connection; read that stream, or close it before you open a new one".into(),
                ));
            }
            state.bulletins_open = true;
        }
        // Subscribe to events before the request, so no bulletin is missed.
        // On a send error, dropping the stream clears the open flag.
        let stream = BulletinStream {
            ib: self.ib.clone(),
            events: self.ib.events(),
            open: true,
        };
        self.ib.req_news_bulletins(all)?;
        Ok(stream)
    }
}

/// Live news headlines, in the order TWS sends them; see [`News::ticks`].
#[derive(Debug)]
pub struct NewsTickStream {
    route: Route,
}

impl NewsTickStream {
    /// The next headline. `None` after [`NewsTickStream::close`]; an error
    /// when TWS refuses the subscription (for example "invalid tick type"
    /// without the API news subscription) or the connection closes. The
    /// stream ends after an error.
    pub async fn next(&mut self) -> Option<Result<NewsHeadline>> {
        loop {
            let headline = match self.route.next("the news headline stream").await? {
                Ok(Incoming::TickNews {
                    time_stamp,
                    provider_code,
                    article_id,
                    headline,
                    extra_data,
                    ..
                }) => epoch_time(time_stamp)
                    .ok_or_else(|| {
                        Error::Invalid(format!(
                            "TWS sent the news time {time_stamp}, which is not a time since the Unix epoch; report it to ibkit with the TWS version"
                        ))
                    })
                    .map(|time| NewsHeadline {
                        time,
                        provider: provider_code,
                        article_id,
                        headline,
                        extra_data: (!extra_data.is_empty()).then_some(extra_data),
                    }),
                Ok(_) => continue,
                Err(e) => Err(e),
            };
            if headline.is_err() {
                self.close();
            }
            return Some(headline);
        }
    }

    /// Cancel the subscription. Dropping the stream does the same.
    pub fn close(&mut self) {
        self.route.close();
    }
}

/// IB's news bulletins as they arrive; see [`News::bulletins`].
///
/// A reader that falls behind by more than the event buffer loses the
/// oldest bulletins.
#[derive(Debug)]
pub struct BulletinStream {
    ib: IB,
    events: broadcast::Receiver<Event>,
    open: bool,
}

impl BulletinStream {
    /// The next bulletin. `None` after [`BulletinStream::close`]; an error
    /// when the connection closes, which ends the stream.
    pub async fn next(&mut self) -> Option<Result<Bulletin>> {
        while self.open {
            match self.events.recv().await {
                Ok(Event::NewsBulletin(b)) => {
                    return Some(Ok(Bulletin {
                        id: b.msg_id,
                        kind: BulletinKind::from_tws(b.msg_type),
                        message: b.message,
                        exchange: b.orig_exchange,
                    }));
                }
                Ok(Event::Disconnected(_)) | Err(broadcast::error::RecvError::Closed) => {
                    self.close();
                    return Some(Err(Error::Disconnected("the bulletin stream")));
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
            }
        }
        None
    }

    /// Cancel the subscription. Dropping the stream does the same.
    pub fn close(&mut self) {
        if std::mem::take(&mut self.open) {
            self.ib.state().bulletins_open = false;
            if self.ib.is_connected()
                && let Err(e) = self.ib.cancel_news_bulletins()
            {
                tracing::warn!(error = %e, "cancelling the bulletin stream failed");
            }
        }
    }
}

impl Drop for BulletinStream {
    fn drop(&mut self) {
        self.close();
    }
}
