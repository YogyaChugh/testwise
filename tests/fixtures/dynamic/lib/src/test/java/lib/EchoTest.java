package lib;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class EchoTest {
    @Test
    void echoes() {
        assertEquals("abab", new Echo().echo("ab"));
    }
}
