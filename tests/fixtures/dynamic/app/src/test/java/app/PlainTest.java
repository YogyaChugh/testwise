package app;

import static org.junit.jupiter.api.Assertions.assertEquals;

import lib.Greeter;
import org.junit.jupiter.api.Test;

/** No reflection: it stays as narrow as the classes it names. */
class PlainTest {
    @Test
    void greetsDirectly() {
        assertEquals("Hello, Bo", Greeter.greet("Bo"));
    }
}
