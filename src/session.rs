//! One command's view of the network: domains, keys, and capsules, all verified.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use agent_first_data::secret::SecretString;
use substrate::client::synapse::SynapseClient;
use substrate::client::{self, Credential, HttpClient};
use substrate::{
    CheckedCapsule, CmnUri, Core, DEFAULT_MAX_SERIAL_JUMP, Domain, DomainStatePin,
    ErrorCode as Protocol, Key, KeyEvidence, KeyTrustRefreshPolicy, KeyTrustWitnessPolicy,
    VerifiedCapsule, VerifiedDomain, check_not_in_future,
};

use crate::cache::Cache;
use crate::config::{HyphaConfig, ResolvedSynapse};
use crate::error::{ErrorCode, HyphaError, Result};
use crate::sink::{EventSink, HyphaEvent};
use crate::state::TrustState;

/// How long to wait for a server that sends nothing. Large files may take any time.
const SILENCE_LIMIT: Duration = Duration::from_secs(60);

pub struct Session<'a> {
    pub config: HyphaConfig,
    pub cache: Cache,
    pub state: TrustState,
    pub http: HttpClient,
    pub sink: &'a dyn EventSink,
    /// Domains resolved by this command.
    domains: Mutex<HashMap<Domain, VerifiedDomain>>,
}

/// Build the HTTP client that the configuration asks for.
pub fn http_client(config: &HyphaConfig) -> Result<HttpClient> {
    let mut builder = HttpClient::builder().read_timeout(SILENCE_LIMIT);
    if let Some(url) = &config.network.proxy_url {
        builder = builder.proxy(url)?;
    }
    if let Some(url) = &config.network.onion_proxy_url {
        builder = builder.onion_proxy(url)?;
    }
    if let Some(url) = &config.network.i2p_proxy_url {
        builder = builder.i2p_proxy(url)?;
    }
    Ok(builder.build()?)
}

/// A client of the Synapse a command uses.
pub fn synapse_client(http: &HttpClient, node: &ResolvedSynapse) -> Result<SynapseClient> {
    let credential = node
        .token_secret
        .as_ref()
        .map(|token| Credential::bearer(token.expose_secret()))
        .transpose()?;
    Ok(SynapseClient::new(
        http.clone(),
        &node.synapse_url,
        credential,
    ))
}

/// Whether the failure means "no answer", as opposed to an answer that refuses.
fn is_unreachable(error: &HyphaError) -> bool {
    error.retryable || error.is_protocol(Protocol::HttpNetworkUnavailable)
}

fn untrusted(message: String) -> HyphaError {
    substrate::Error::new(Protocol::KeyUntrusted, message).into()
}

impl<'a> Session<'a> {
    pub fn open(sink: &'a dyn EventSink) -> Result<Self> {
        let (config, unknown_keys) = HyphaConfig::load_with_unknown_keys()?;
        let session = Self {
            http: http_client(&config)?,
            cache: Cache::open(&config),
            state: TrustState::open()?,
            config,
            sink,
            domains: Mutex::new(HashMap::new()),
        };
        if !unknown_keys.is_empty() {
            session.warn(format!(
                "the configuration has unknown keys: {}",
                unknown_keys.join(", ")
            ));
        }
        Ok(session)
    }

    pub fn warn(&self, message: impl Into<String>) {
        self.sink.emit(HyphaEvent::Warn {
            message: message.into(),
        });
    }

    /// The Synapse for this command, and the URL it is at.
    pub fn synapse(
        &self,
        selector: Option<&str>,
        token: Option<SecretString>,
    ) -> Result<(SynapseClient, String)> {
        let node = crate::config::resolve_synapse(&self.config, selector, token)?;
        Ok((synapse_client(&self.http, &node)?, node.synapse_url))
    }

    /// The stored credential for a domain's restricted content.
    pub fn credential(&self, domain: &Domain) -> Result<Option<Credential>> {
        crate::config::load_credential(domain)?
            .map(|token| Credential::bearer(token.expose_secret()).map_err(HyphaError::from))
            .transpose()
    }

    fn is_offline(&self) -> bool {
        self.config.cache.key_trust_refresh_mode == KeyTrustRefreshPolicy::Offline
    }

    fn skew_ms(&self) -> u64 {
        self.config
            .cache
            .clock_skew_tolerance_s
            .saturating_mul(1000)
    }

    /// The current verified state of a domain.
    pub async fn domain(&self, domain: &Domain) -> Result<VerifiedDomain> {
        if let Some(known) = self.lock_domains().get(domain) {
            return Ok(known.clone());
        }
        let found = match self.cached_domain(domain)? {
            Some(cached) => cached,
            None if self.is_offline() => {
                return Err(HyphaError::with_hint(
                    ErrorCode::NotCached,
                    format!("{domain} is not in the cache, and key trust is set to offline"),
                    "run: hypha config unset cache.key_trust_refresh_mode",
                ));
            }
            None => {
                let pin = self.state.domain(domain)?.map(|memory| memory.pin);
                let fetched =
                    client::fetch_domain(&self.http, domain, pin.as_ref(), DEFAULT_MAX_SERIAL_JUMP)
                        .await?;
                let now = crate::time::now_epoch_ms();
                // Another command may have advanced the pin meanwhile, so it is checked
                // again when it is stored.
                self.state
                    .accept(&fetched.domain, DEFAULT_MAX_SERIAL_JUMP, now)?;
                self.cache
                    .store_domain_entry(domain, fetched.domain.entry().raw(), now)?;
                fetched.domain
            }
        };
        self.lock_domains().insert(domain.clone(), found.clone());
        Ok(found)
    }

    fn lock_domains(&self) -> std::sync::MutexGuard<'_, HashMap<Domain, VerifiedDomain>> {
        self.domains
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A stored `cmn.json` that policy still allows to use. It has to be exactly the
    /// state that is pinned.
    fn cached_domain(&self, domain: &Domain) -> Result<Option<VerifiedDomain>> {
        let policy = self.config.cache.key_trust_refresh_mode;
        if policy == KeyTrustRefreshPolicy::Always {
            return Ok(None);
        }
        let Some((document, fetched_at)) = self.cache.domain_entry(domain) else {
            return Ok(None);
        };
        let ttl = self.config.cache.cmn_ttl_s.saturating_mul(1000);
        let now = crate::time::now_epoch_ms();
        let fresh = fetched_at <= now && now - fetched_at < ttl;
        if !fresh && !self.is_offline() {
            return Ok(None);
        }
        let Some(memory) = self.state.domain(domain)? else {
            return Ok(None);
        };
        Ok(VerifiedDomain::verify(document, domain)
            .ok()
            .filter(|cached| DomainStatePin::of(cached).is_ok_and(|pin| pin == memory.pin)))
    }

    /// Evidence that a key belongs to a domain, from memory, the domain, or a witness.
    pub async fn key_evidence(&self, domain: &Domain, key: &Key) -> Result<KeyEvidence> {
        let policy = self.config.cache.key_trust_refresh_mode;
        if policy != KeyTrustRefreshPolicy::Always
            && let Some(evidence) = self.remembered_key(domain, key)?
        {
            return Ok(evidence);
        }
        if self.is_offline() {
            return Err(untrusted(format!(
                "{key} of {domain} is not remembered, and key trust is set to offline"
            )));
        }
        match self.domain(domain).await {
            Ok(entry) => {
                // A reachable domain has the last word: no witness overrides a refusal.
                let evidence = entry.key_evidence(key)?;
                self.state
                    .remember_key(&evidence, crate::time::now_epoch_ms())?;
                Ok(evidence)
            }
            Err(error) if is_unreachable(&error) => self
                .witnessed_key(domain, key)
                .await?
                .ok_or_else(|| error.context(format!("cannot confirm the key of {domain}"))),
            Err(error) => Err(error),
        }
    }

    fn remembered_key(&self, domain: &Domain, key: &Key) -> Result<Option<KeyEvidence>> {
        let Some(memory) = self.state.domain(domain)? else {
            return Ok(None);
        };
        let ttl = self
            .config
            .cache
            .key_trust_ttl_s
            .saturating_mul(1000)
            .saturating_add(self.skew_ms());
        let now = crate::time::now_epoch_ms();
        Ok(memory
            .keys
            .get(key.as_str())
            .filter(|known| {
                known.confirmed_at_epoch_ms <= now.saturating_add(self.skew_ms())
                    && now.saturating_sub(known.confirmed_at_epoch_ms) < ttl
            })
            .map(|known| {
                KeyEvidence::remembered(domain.clone(), key.clone(), known.retired_at_epoch_ms)
            }))
    }

    /// Ask the default Synapse what it saw at a domain that does not answer. The answer
    /// is used for this command only.
    async fn witnessed_key(&self, domain: &Domain, key: &Key) -> Result<Option<KeyEvidence>> {
        let cache = &self.config.cache;
        let memory = self.state.domain(domain)?;
        if cache.key_trust_synapse_witness_mode == KeyTrustWitnessPolicy::RequireDomain
            || (cache.require_domain_first_key && memory.is_none())
            || self.config.defaults.synapse_domain.is_none()
        {
            return Ok(None);
        }
        let (synapse, _) = self.synapse(None, None)?;
        let witnessed = match synapse.domain_entry(domain).await {
            Ok(stored) => VerifiedDomain::verify(stored.document, domain),
            Err(error) => Err(error),
        };
        let witnessed = match witnessed {
            Ok(witnessed) => witnessed,
            Err(error) => {
                self.warn(format!("the Synapse cannot vouch for {domain}: {error}"));
                return Ok(None);
            }
        };
        // A witness may not contradict what the domain itself said before.
        DomainStatePin::advance(
            memory.as_ref().map(|memory| &memory.pin),
            &witnessed,
            DEFAULT_MAX_SERIAL_JUMP,
        )?;
        let evidence = witnessed.key_evidence(key)?;
        Ok(Some(KeyEvidence::witnessed(
            domain.clone(),
            key.clone(),
            evidence.retired_at_epoch_ms(),
        )))
    }

    /// Get the object that a URI names and verify it: kind, hash, signatures, and both
    /// keys. The kind has to be the one asked for.
    pub async fn capsule<C: Core>(&self, uri: &CmnUri) -> Result<VerifiedCapsule<C>> {
        uri.require(C::URI_KIND)?;
        let cached = self.cache.object(uri).and_then(|(raw, age)| {
            let checked = CheckedCapsule::check(raw, Some(uri)).ok()?;
            Some((checked, age))
        });
        // The object never changes, but how its host offers it can.
        let ttl = Duration::from_secs(self.config.cache.cmn_ttl_s);
        let checked = match cached {
            Some((cached, age)) if age < ttl || self.is_offline() => {
                return self.confirm(cached).await;
            }
            cached => match (self.fetch_capsule::<C>(uri).await, cached) {
                (Ok(fetched), _) => fetched,
                (Err(error), Some((cached, _))) if is_unreachable(&error) => {
                    return self.confirm(cached).await;
                }
                (Err(error), _) => return Err(error),
            },
        };
        let verified = self.confirm(checked).await?;
        self.cache.store_object(uri, verified.document().raw())?;
        Ok(verified)
    }

    async fn fetch_capsule<C: Core>(&self, uri: &CmnUri) -> Result<CheckedCapsule<C>> {
        let host = self.domain(uri.domain()).await?;
        let credential = self.credential(uri.domain())?;
        Ok(client::fetch_capsule::<C>(&self.http, host.core(), uri, credential.as_ref()).await?)
    }

    /// Confirm the keys of a capsule, wherever it came from.
    pub async fn confirm<C: Core>(&self, checked: CheckedCapsule<C>) -> Result<VerifiedCapsule<C>> {
        let document = checked.document();
        let core = document.core();
        check_not_in_future(
            core.declared_at_epoch_ms(),
            crate::time::now_epoch_ms(),
            self.skew_ms(),
        )?;
        let author = self.key_evidence(core.domain(), core.key()).await?;
        let host_domain = document.uri().domain().clone();
        let host = match self.domain(&host_domain).await {
            Ok(entry) => entry.host_evidence(&checked)?,
            Err(error) if is_unreachable(&error) || error.code == ErrorCode::NotCached => {
                self.remembered_host(&host_domain, &checked)?.ok_or(error)?
            }
            Err(error) => return Err(error),
        };
        Ok(checked.confirm(&author, &host)?)
    }

    /// For content in the cache whose host does not answer: a remembered key that signed it.
    fn remembered_host<C: Core>(
        &self,
        domain: &Domain,
        capsule: &CheckedCapsule<C>,
    ) -> Result<Option<KeyEvidence>> {
        let Some(memory) = self.state.domain(domain)? else {
            return Ok(None);
        };
        for text in memory.keys.keys() {
            if let Ok(key) = Key::parse(text)
                && capsule.document().verify_capsule_signature(&key).is_ok()
            {
                return self.remembered_key(domain, &key);
            }
        }
        Ok(None)
    }
}
