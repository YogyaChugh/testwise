package tagged;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class LightTest {
    @Test
    void adds() {
        assertEquals(3, new Adder().add(1, 2));
    }
}
