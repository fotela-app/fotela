"""Which of Overture's listed places are sights: by the whole words of their kind and class."""

WORDS = (
    "aquarium arena attraction beach castle cathedral church gallery garden historic landmark library memorial monument"
    " mosque museum palace park plaza shrine stadium temple theater theatre viewpoint worship zoo"
).split()
# "parking" is a word of its own; the rest are kinds that share a word with a sight.
NOT = "home kindergarten parking rental service services store".split()


def is_sight(kind, place_class):
    words = set(f"{kind or ''}_{place_class or ''}".split("_"))
    return bool(words & set(WORDS)) and not words & set(NOT)


def sql(kind, place_class):
    """The same as a condition of DuckDB's."""
    words = f"string_split(concat(coalesce({kind}, ''), '_', coalesce({place_class}, '')), '_')"
    return f"(list_has_any({words}, {WORDS}) AND NOT list_has_any({words}, {NOT}))"
