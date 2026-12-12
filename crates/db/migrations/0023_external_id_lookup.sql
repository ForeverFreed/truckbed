-- Finding titles by an external id (`items::match_external`): which library title has this
-- TMDB, IMDb or other provider's id.
CREATE INDEX item_external_ids_provider_value ON item_external_ids (provider, value);
