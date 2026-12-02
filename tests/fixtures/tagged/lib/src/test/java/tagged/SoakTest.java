package tagged;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

@Slow
class SoakTest {
    @Test
    void addsForAWhile() {
        assertEquals(4, new Adder().add(2, 2));
    }
}
