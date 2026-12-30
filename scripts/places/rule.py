"""Which area is the town, and the names put right by hand. OpenSpec place-names, D4; what is
taken from Nominatim and Immich ReverseGeo is the idea alone, no code and no table.
"""
import re

# The tier of a kind of area, the lowest first. A locality has a class when Overture calls it a
# city, town, village or hamlet; councils and boroughs have none.
CLASSED, LOCAL_ADMIN, UNCLASSED, COUNTY = range(1, 5)
CLASSES = {"hamlet": 1, "village": 2, "town": 3, "city": 4, "megacity": 5}
# The county is the prefecture city, or the municipality.
COUNTY_FIRST = {"CN", "PT"}
# The county comes before a locality without a class: there those are quarters and parishes.
COUNTY_BEFORE_UNCLASSED = {"DE", "GB", "IN", "KR", "TH"}
# A locality comes before the local administration, which is a pasha's or a caid's district.
UNCLASSED_BEFORE_ADMIN = {"MA"}
# Of localities the smallest: the larger ones are districts and councils.
SMALLEST = {"AU", "ES"}
# The district or the emirate is the name people use, so no town is looked for nearby.
NO_SHORE = {"AE", "HK", "MO"}
# Israeli regional councils in the West Bank: their outlines lie over Palestinian towns (the
# user's decision, 2026-12-30).
NEVER_A_TOWN = {
    ("XW", f"{name} Regional Council")
    for name in ("Arvot Hayarden", "Gush Etzion", "Har Hevron", "Mateh Binyamin", "Megilot Yam HaMelakh", "Shomron")
}
LONDON = {
    "Barking and Dagenham", "Barnet", "Bexley", "Brent", "Bromley", "Camden", "City of London", "Croydon", "Ealing",
    "Enfield", "Greenwich", "Hackney", "Hammersmith and Fulham", "Haringey", "Harrow", "Havering", "Hillingdon",
    "Hounslow", "Islington", "Kensington and Chelsea", "Kingston upon Thames", "Lambeth", "Lewisham", "Merton",
    "Newham", "Redbridge", "Richmond upon Thames", "Southwark", "Sutton", "Tower Hamlets", "Waltham Forest",
    "Wandsworth", "Westminster",
}
LONDON_BOX = (-0.52, 51.28, 0.34, 51.70)
DISTRICT = "District of "


def rank_key(kind, country, name, cls, size, population, key):
    """What orders the areas of one country, the town first; None for one that is never the town."""
    if (country, name) in NEVER_A_TOWN:
        return None
    largest, score = -size, CLASSES.get(cls, 0)
    if kind == "locality":
        tier = CLASSED if score else UNCLASSED
        if tier == UNCLASSED and country in UNCLASSED_BEFORE_ADMIN:
            tier = LOCAL_ADMIN - 0.5
        if country in SMALLEST:
            largest, score = size, 0
    elif kind == "localadmin":
        tier, score = LOCAL_ADMIN, 0
    elif kind == "county":
        score = 0
        if country in COUNTY_FIRST:
            tier = 0
        else:
            tier = UNCLASSED - 0.5 if country in COUNTY_BEFORE_UNCLASSED else COUNTY
    else:
        return None
    return tier, -score, largest, -(population or 0), key


def one(text, between):
    """One spelling of a name that holds several, "德国;德國": the first in simplified Chinese (all of
    whose characters GB 2312 has), or else the first."""
    spellings = [part.strip() for part in re.split(f"[{between}]", text or "") if part.strip()]
    for spelling in spellings:
        try:
            spelling.encode("gb2312")
        except UnicodeEncodeError:
            continue
        return spelling
    return spellings[0] if spellings else None


def spelled(name, en, zh):
    """The local name, the English and the Chinese one, each in one spelling. A slash also stands between
    Chinese spellings, but in a local name between its languages: "België / Belgique / Belgien"."""
    first = [part.strip() for part in name.split(";") if part.strip()]
    en = [part.strip() for part in (en or "").split(";") if part.strip()]
    return first[0] if first else name, en[0] if en else None, one(zh, ";/")


def renamed(country, region, name, en, zh):
    """A name nobody uses, put right: the words an office adds, and Canberra's districts."""
    if country == "AU" and region == "Australian Capital Territory" and name.startswith(DISTRICT):
        short = name.removeprefix(DISTRICT)
        if short == "Canberra Central":
            return "Canberra", None, "堪培拉"
        return short, None, None
    if country == "MA" and not en:
        # "Tétouan تطوان": the part in Latin letters is what a page in English shows.
        latin = re.match(r"[A-Za-zÀ-ɏ' ’-]+", name)
        en = latin.group().strip() if latin and latin.group().strip() else None
    if en:
        short = re.sub(r" Municipality$", "", re.sub(r"^Municipality of ", "", en))
        if country == "CN" and name.endswith("市"):
            short = short.removesuffix(" City")
        en = short
    return name, en, zh
