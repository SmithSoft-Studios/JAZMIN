package za.co.smithsoft.jazmin;

/**
 * A filter in JAZMIN's filter language, the same in every library: {@code {"country": "ZA", "score": {"gte": 50}}}.
 * It is JSON text, and stays so: the documentation of the format describes it.
 */
public final class Filter {
    final String json;

    private Filter(String json) {
        this.json = json;
    }

    /** A filter from its JSON text, an object. Text that is not a JSON object is refused. */
    public static Filter json(String json) {
        return new Filter(Json.checked(json, "The filter", '{'));
    }

    /** The filter's JSON text. */
    @Override
    public String toString() {
        return json;
    }
}
