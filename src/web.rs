use axum::{
    extract::{DefaultBodyLimit, Query, State},
    http::{header, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use citation_loom::engine::{bibtex, Edge, Engine};
use citation_loom::identity::Work;
use citation_loom::model::{identity_url, sha256, Date, Error, Result};
use citation_loom::query::Rank;
use citation_loom::store::{Head, Store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

struct App {
    path: PathBuf,
    cache: Mutex<Option<Arc<Engine>>>,
    requests: tokio::sync::Semaphore,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    as_of: Option<Date>,
    generation: Option<u64>,
    epoch: Option<u64>,
}

impl App {
    async fn apply<T: Send + 'static>(
        self: Arc<Self>,
        scope: Scope,
        operation: impl FnOnce(&Engine, &mut Store) -> Result<T> + Send + 'static,
    ) -> std::result::Result<T, ApiError> {
        let _slot = self.requests.try_acquire().map_err(|_| {
            ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "busy",
                "the local query queue is full".into(),
            )
        })?;
        let app = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut store = Store::open(&app.path)?;
            let mut cache = app
                .cache
                .lock()
                .map_err(|_| Error::Conflict("search cache unavailable".into()))?;
            let current = store.head()?;
            if scope
                .epoch
                .is_some_and(|epoch| epoch != current.revocation_epoch)
            {
                return Err(Error::Conflict(
                    "source rights changed; rerun the search".into(),
                ));
            }
            let wanted = Head {
                generation: scope.generation.unwrap_or(current.generation),
                revocation_epoch: current.revocation_epoch,
            };
            let engine = if let Some(cached) = cache
                .as_ref()
                .filter(|e| e.head == wanted && e.as_of == scope.as_of)
            {
                cached.clone()
            } else {
                let built = Arc::new(citation_loom::prepared::open(
                    &mut store,
                    scope.generation,
                    scope.as_of,
                )?);
                if built.head.revocation_epoch != wanted.revocation_epoch {
                    return Err(Error::Conflict(
                        "source rights changed; rerun the search".into(),
                    ));
                }
                *cache = Some(built.clone());
                built
            };
            drop(cache);
            let value = operation(&engine, &mut store)?;
            if store.head()?.revocation_epoch != engine.head.revocation_epoch {
                return Err(Error::Conflict(
                    "source rights changed; rerun the search".into(),
                ));
            }
            Ok(value)
        })
        .await
        .map_err(|_| {
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "worker",
                "query worker failed".into(),
            )
        })?
        .map_err(ApiError::from)
    }
}

struct ApiError(StatusCode, &'static str, String);

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        let (status, code) = match error {
            Error::Invalid(_) | Error::Json(_) => (StatusCode::BAD_REQUEST, "invalid_input"),
            Error::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            Error::Missing(_) => (StatusCode::NOT_FOUND, "not_found"),
            _ => (StatusCode::INTERNAL_SERVER_ERROR, "storage"),
        };
        let message = if status.is_server_error() {
            "local index operation failed".into()
        } else {
            error.to_string()
        };
        Self(status, code, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"code":self.1,"message":self.2}))).into_response()
    }
}

#[derive(Deserialize)]
struct Search {
    q: Option<String>,
    natural: Option<bool>,
    filters: Option<String>,
    rank: Option<Rank>,
    limit: Option<usize>,
    offset: Option<usize>,
    as_of: Option<Date>,
    generation: Option<u64>,
    epoch: Option<u64>,
}

async fn search(
    State(app): State<Arc<App>>,
    Query(args): Query<Search>,
) -> std::result::Result<impl IntoResponse, ApiError> {
    let scope = Scope {
        as_of: args.as_of,
        generation: args.generation,
        epoch: args.epoch,
    };
    let result = app
        .apply(scope, move |engine, _| {
            let query = args.q.as_deref().unwrap_or_default();
            let rank = args.rank.unwrap_or_default();
            let limit = args.limit.unwrap_or(15);
            let offset = args.offset.unwrap_or(0);
            if args.natural.unwrap_or_default() {
                engine.natural_search(
                    query,
                    args.filters.as_deref().unwrap_or_default(),
                    rank,
                    limit,
                    offset,
                )
            } else {
                engine.search(query, rank, limit, offset)
            }
        })
        .await?;
    Ok(Json(result))
}

#[derive(Deserialize)]
struct Details {
    id: String,
    as_of: Option<Date>,
    generation: Option<u64>,
    epoch: Option<u64>,
}

#[derive(Serialize)]
struct LinkedEdge {
    #[serde(flatten)]
    edge: Edge,
    target_url: Option<String>,
}

async fn details(
    State(app): State<Arc<App>>,
    Query(args): Query<Details>,
) -> std::result::Result<impl IntoResponse, ApiError> {
    let scope = Scope {
        as_of: args.as_of,
        generation: args.generation,
        epoch: args.epoch,
    };
    let result = app
        .apply(scope, move |engine, store| {
            let work = engine.work(&args.id)?;
            let keys = work.members.iter().map(|m| m.key.as_str()).collect::<Vec<_>>();
            let revisions = store.history(&engine.head,engine.as_of,&keys)?;
            let edges: Vec<_> = engine.trail(&args.id,1)?.into_iter().map(|edge| {
                let target_url = if edge.resolved { None } else { identity_url(&edge.to) };
                LinkedEdge { edge, target_url }
            }).collect();
            Ok(
                json!({"work":work,"edges":edges,"access":work.access(),
                  "canonical_url":identity_url(&work.id),"bibtex":bibtex([work]),"revisions":revisions}),
            )
        })
        .await?;
    Ok(Json(result))
}

async fn stats(
    State(app): State<Arc<App>>,
    Query(scope): Query<Scope>,
) -> std::result::Result<impl IntoResponse, ApiError> {
    Ok(Json(
        app.apply(scope, |engine, _| Ok(engine.stats())).await?,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    ids: Vec<String>,
    as_of: Option<Date>,
    generation: Option<u64>,
    epoch: Option<u64>,
    format: String,
}

pub fn paper_set(engine: &Engine, works: &[&Work]) -> Result<Value> {
    use std::collections::BTreeMap;
    let mut items = BTreeMap::new();
    for work in works {
        let records: Vec<_> = work.members.iter().map(|member| {
            let mut record = member.record.clone();
            let text = record.text.take().map(|t| json!({"kind":t.kind,"license":t.license,"source":t.source,"sha256":sha256(t.text.as_bytes())}));
            json!({"key":member.key,"record":record,"receipt":member.receipt,"text_digest":text})
        }).collect();
        items.insert(&work.id, records);
    }
    let data = json!({"schema":1,"head":engine.head,"as_of":engine.as_of,"works":items});
    let digest = sha256(&serde_json::to_vec(&data)?);
    Ok(json!({"paper_set":data,"sha256":digest}))
}

async fn export(
    State(app): State<Arc<App>>,
    Json(args): Json<Export>,
) -> std::result::Result<Response, ApiError> {
    if args.ids.is_empty() || args.ids.len() > 100 {
        return Err(Error::Invalid("export requires 1 to 100 identifiers".into()).into());
    }
    let scope = Scope {
        as_of: args.as_of,
        generation: args.generation,
        epoch: args.epoch,
    };
    app.apply(scope, move |engine, _| {
        let works = args
            .ids
            .iter()
            .map(|id| engine.work(id))
            .collect::<Result<Vec<_>>>()?;
        match args.format.as_str() {
            "bibtex" => Ok((
                [
                    (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                    (
                        header::CONTENT_DISPOSITION,
                        "attachment; filename=citations.bib",
                    ),
                ],
                bibtex(works),
            )
                .into_response()),
            "json" => Ok((
                [(
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=paper-set.json",
                )],
                Json(paper_set(engine, &works)?),
            )
                .into_response()),
            _ => Err(Error::Invalid(
                "export format must be bibtex or json".into(),
            )),
        }
    })
    .await
}

async fn protect(request: axum::extract::Request, next: Next) -> Response {
    if let Some(host) = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
    {
        let is_local = host
            .parse::<SocketAddr>()
            .is_ok_and(|a| a.ip().is_loopback())
            || host == "localhost"
            || host
                .strip_prefix("localhost:")
                .is_some_and(|p| p.parse::<u16>().is_ok());
        if !is_local {
            return ApiError(
                StatusCode::FORBIDDEN,
                "origin",
                "loopback host required".into(),
            )
            .into_response();
        }
        if request.method() == axum::http::Method::POST {
            if let Some(origin) = request
                .headers()
                .get(header::ORIGIN)
                .and_then(|v| v.to_str().ok())
            {
                if origin.strip_prefix("http://") != Some(host) {
                    return ApiError(
                        StatusCode::FORBIDDEN,
                        "origin",
                        "same-origin request required".into(),
                    )
                    .into_response();
                }
            }
        }
    } else {
        return ApiError(
            StatusCode::FORBIDDEN,
            "origin",
            "loopback host required".into(),
        )
        .into_response();
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::CONTENT_SECURITY_POLICY,HeaderValue::from_static(
        "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
    ));
    response
}

fn asset(ty: &'static str, body: &'static str) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, ty)], body)
}

pub async fn serve(path: PathBuf, bind: SocketAddr) -> anyhow::Result<()> {
    if !bind.ip().is_loopback() {
        anyhow::bail!("the local server must bind to loopback");
    }
    let app = Arc::new(App {
        path,
        cache: Mutex::new(None),
        requests: tokio::sync::Semaphore::new(4),
    });
    let router = Router::new()
        .route(
            "/",
            get(|| async {
                asset(
                    "text/html; charset=utf-8",
                    include_str!("../web/index.html"),
                )
            }),
        )
        .route(
            "/app.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../web/dist/app.js"),
                )
            }),
        )
        .route(
            "/style.css",
            get(|| async { asset("text/css; charset=utf-8", include_str!("../web/style.css")) }),
        )
        .route("/api/search", get(search))
        .route("/api/work", get(details))
        .route("/api/stats", get(stats))
        .route("/api/export", post(export))
        .layer(DefaultBodyLimit::max(24 * 1024))
        .layer(middleware::from_fn(protect))
        .with_state(app);
    let listener = tokio::net::TcpListener::bind(bind).await?;
    println!("Listening at http://{}", listener.local_addr()?);
    axum::serve(listener, router).await?;
    Ok(())
}
