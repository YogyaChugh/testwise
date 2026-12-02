package extra;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class FarewellSlowTest {
    @Test
    void saysGoodbye() {
        assertEquals("Bye, Ann", new Farewell().bye("Ann"));
    }
}
