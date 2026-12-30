# lundflix

lundflix keeps a catalog of movies and TV shows, gathered from several sources, and watches the libraries of the Plex servers it's connected to.

## Language

### Sources

**Source**:
An outside service that tells lundflix what exists: IMDb, TMDB, TVmaze and the download source. Plex isn't one, because it tells lundflix what a provider has.
_Avoid_: Provider, feed

**Import**:
A one-time load of a source's data.
_Avoid_: Seed, sync

**Sync**:
Bringing what lundflix has from a source up to date, over and over.
_Avoid_: Import, refresh

### Catalog

**Catalog**:
Every movie and TV show lundflix knows about, with their seasons and episodes, whether or not a provider has them. Downloads aren't part of it.
_Avoid_: Library, database

**Title**:
A movie or TV show, when it doesn't matter which. What it's called is its name.
_Avoid_: Using "title" for a name

**Movie**:
A film, including one made for TV.
_Avoid_: Film

**TV show**:
A show with episodes, including a mini-series. "Show" is fine where it's clear.
_Avoid_: Series, program

**Kind**:
What sort of movie or TV show a title is, going by IMDb: a movie or a TV movie, a series or a mini-series. It is unknown for a show IMDb doesn't have.
_Avoid_: Type

**Type**:
TVmaze's label for a TV show, such as Scripted or News, which decides whether the catalog keeps it.
_Avoid_: Kind, genre

**Score**:
How high a title ranks against the others, from how popular, recent and well rated it is.
_Avoid_: Rating, rank

**Weight**:
TVmaze's measure of how popular a TV show is, from 0 to 100.
_Avoid_: Popularity, rank

**Season**:
A numbered group of a TV show's episodes, as TVmaze divides them.

**Episode**:
One part of a TV show, belonging to a season.

**Special**:
An episode outside its season's numbering. The catalog keeps only the ones TVmaze calls significant.
_Avoid_: Bonus episode, extra

**Air date**:
The calendar date TVmaze lists for an episode.
_Avoid_: Release date

**Air time**:
The exact moment an episode airs. It is unknown for an episode that only has an air date.
_Avoid_: Airstamp, release time

**Digital release date**:
The first day a movie can be bought or streamed in the US.
_Avoid_: Release date

**Remove**:
To delete something from the catalog.
_Avoid_: Clear

**Clear**:
To empty what one source gave for a title that stays in the catalog.
_Avoid_: Remove

### Downloads

**Download source**:
The site lundflix reads downloads from.

**Download**:
One item the download source lists, and the file it offers for it.

**Availability**:
How many others can send the download now.

**Demand**:
How many others are fetching the download now.

**Completed**:
How many times the download has been fetched in full.

**Free**:
Fetching the download doesn't count against our account.

### Providers

**Provider**:
A Plex server lundflix is connected to. There can be several, all reached with the same Plex account.
_Avoid_: Server, source

**Library**:
All the movies and TV shows one provider has.
_Avoid_: Catalog, collection

**Section**:
One of the parts Plex divides a provider's library into, such as its movies.
_Avoid_: Library

### Notifications

**Check**:
One look at a provider's library for what has been added since the last look.
_Avoid_: Sync, poll

**Recently added**:
Added to a provider's library since the last check.
_Avoid_: New, latest

**Held**:
A recently added episode that is waiting to be sent along with others from its show. It is sent once the show goes quiet, or after a maximum wait if more keep arriving.
_Avoid_: Pending, queued

**Quiet**:
A show that has had no new episodes for a few minutes.
_Avoid_: Idle, settled
