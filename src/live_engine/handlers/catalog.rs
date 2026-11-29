//! Catalog, Explore, Moods, Entity, Collection & Search command handlers.

use std::collections::HashMap;

use resonance_contract::{CatalogExtProvider, MusicProvider};

use super::fetch_and_send_related;
use crate::live_engine::{AppEngine, EngineCommand, LiveUpdate};

impl AppEngine {
    pub(in crate::live_engine) fn dispatch_catalog(&self, cmd: EngineCommand) {
        let provider = self.provider.clone();
        let tx = self.tx.clone();
        match cmd {
            EngineCommand::LoadHome => {
                self.rt.spawn(async move {
                    match provider.home_with_mood(None).await {
                        Ok((sections, chips)) => {
                            let _ = tx.send(LiveUpdate::HomeMoodLoaded {
                                mood: None,
                                chips,
                                result: Ok(sections),
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(LiveUpdate::HomeMoodLoaded {
                                mood: None,
                                chips: Vec::new(),
                                result: Err(e.to_string()),
                            });
                        }
                    }
                });
            }
            EngineCommand::LoadHomeWithMood { mood, params } => {
                self.rt.spawn(async move {
                    match provider.home_with_mood(params.as_deref()).await {
                        Ok((sections, chips)) => {
                            let _ = tx.send(LiveUpdate::HomeMoodLoaded {
                                mood,
                                chips,
                                result: Ok(sections),
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(LiveUpdate::HomeMoodLoaded {
                                mood,
                                chips: Vec::new(),
                                result: Err(e.to_string()),
                            });
                        }
                    }
                });
            }
            EngineCommand::LoadExplore => {
                self.rt.spawn(async move {
                    let res = CatalogExtProvider::explore(provider.as_ref())
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(LiveUpdate::ExplorePageLoaded(res));
                });
            }
            EngineCommand::LoadMoodPlaylists {
                generation,
                mood,
                params,
            } => {
                self.rt.spawn(async move {
                    let res = provider
                        .mood_playlists(&params)
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(LiveUpdate::MoodPlaylistsLoaded {
                        generation,
                        mood,
                        result: res,
                    });
                });
            }
            EngineCommand::LoadAlbumEntity {
                generation,
                browse_id,
            } => {
                self.rt.spawn(async move {
                    let res = CatalogExtProvider::fetch_album(provider.as_ref(), &browse_id)
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(LiveUpdate::AlbumEntityLoaded {
                        generation,
                        result: res,
                    });
                });
            }
            EngineCommand::LoadArtistEntity {
                generation,
                channel_id,
            } => {
                self.rt.spawn(async move {
                    let res = CatalogExtProvider::fetch_artist(provider.as_ref(), &channel_id)
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(LiveUpdate::ArtistEntityLoaded {
                        generation,
                        result: res,
                    });
                });
            }
            EngineCommand::LoadRelatedTracks { video_id } => {
                self.rt.spawn(async move {
                    fetch_and_send_related(&provider, &tx, video_id).await;
                });
            }
            EngineCommand::Search {
                generation,
                query,
                params,
            } => {
                self.rt.spawn(async move {
                    match provider.search_with_params_and_plays(&query, params).await {
                        Ok((res, plays)) => {
                            let _ = tx.send(LiveUpdate::SearchLoaded {
                                generation,
                                query,
                                result: Ok(res),
                                plays,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(LiveUpdate::SearchLoaded {
                                generation,
                                query,
                                result: Err(e.to_string()),
                                plays: HashMap::new(),
                            });
                        }
                    }
                });
            }
            EngineCommand::SearchSuggestions { prefix } => {
                if prefix.trim().is_empty() {
                    return;
                }
                self.rt.spawn(async move {
                    match provider.search_suggestions(&prefix).await {
                        Ok(suggestions) => {
                            let _ = tx.send(LiveUpdate::SearchSuggestionsLoaded {
                                prefix,
                                suggestions,
                            });
                        }
                        Err(e) => {
                            log::debug!("search suggestions skipped for '{prefix}': {e}");
                        }
                    }
                });
            }
            EngineCommand::SearchContinuation {
                generation,
                query,
                category,
                continuation,
            } => {
                self.rt.spawn(async move {
                    let res = provider
                        .search_categorized(&query, category, Some(&continuation))
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(LiveUpdate::SearchContinuationLoaded {
                        generation,
                        query,
                        result: res,
                    });
                });
            }
            EngineCommand::BrowseCollection {
                generation,
                browse_id,
            } => {
                self.rt.spawn(async move {
                    let res = provider
                        .browse_collection(&browse_id)
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(LiveUpdate::CollectionLoaded {
                        generation,
                        result: res,
                    });
                });
            }
            _ => unreachable!("non-catalog command routed to dispatch_catalog"),
        }
    }
}
