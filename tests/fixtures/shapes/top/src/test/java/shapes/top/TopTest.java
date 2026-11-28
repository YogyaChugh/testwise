package shapes.top;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class TopTest {
    @Test
    void summary() {
        assertEquals("3.0 area=8.0", Top.summary());
    }
}
