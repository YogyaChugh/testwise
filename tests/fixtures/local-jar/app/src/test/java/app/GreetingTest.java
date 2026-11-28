package app;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class GreetingTest {
    @Test
    void theLibraryGreets() {
        assertEquals("hello", lib.Greeting.text());
    }
}
