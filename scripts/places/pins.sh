# What scripts/build-places.sh reads, and which file it makes.
# Overture keeps only its last two releases, so an older one cannot be fetched again: the extract
# is kept by the maintainer, and the published file names its inputs by SHA-256.
OVERTURE_RELEASE=2026-12-16.0
# The release, and how many files were made from it before this one, plus one.
PLACES_ID=2026-12-16.1
# What scripts/build-landmarks.sh makes, of the same Overture release.
LANDMARKS_ID=landmarks-2026-12-16.1
# So many of the places in expected-landmarks.tsv have to be named, or the file is refused. Raise it
# with each file that does better.
LANDMARKS_AT_LEAST=67
