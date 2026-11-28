package extra;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class GreeterSlowTest {
    @Test
    void greetsTheWholeWorld() {
        assertEquals("Hello, world", new Greeter().greet("world"));
    }
}
