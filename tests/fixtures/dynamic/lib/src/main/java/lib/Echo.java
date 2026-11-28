package lib;

import java.util.function.UnaryOperator;

/** Loaded by a name built at run time in app.ByNameTest. */
public class Echo {
    public String echo(String text) {
        // A lambda: its bootstrap method names MethodHandles$Lookup, which is not dynamic loading.
        UnaryOperator<String> twice = value -> value + value;
        return twice.apply(text);
    }
}
