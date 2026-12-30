# lundflix

lundflix keeps a catalog of movies and TV shows from IMDb and fills in details from other sources.

## Language

### TMDB

**Due movie**:
A movie in the catalog that TMDB should be asked about: one never checked that has IMDb votes or a known TMDB ID, or one last checked over 150 days ago.
_Avoid_: Stale movie, pending movie

**Changed movie**:
A movie TMDB lists as changed on a given day, whether or not it's in the catalog.
_Avoid_: Updated movie

**Change list**:
TMDB's list of the movies that changed on one UTC day.
_Avoid_: Changes feed, updates

**Finished day**:
A UTC day that ended at least 12 hours ago, so its change list and its movies' details have settled.
_Avoid_: Complete day, past day
