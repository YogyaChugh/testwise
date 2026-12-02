package tagged;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Tag;
import org.junit.jupiter.api.Test;

class MixedTest {
    @Test
    void addsSmall() {
        assertEquals(2, new Adder().add(1, 1));
    }

    @Test
    @Tag("heavy")
    void addsMany() {
        int sum = 0;
        for (int i = 0; i < 1000; i++) {
            sum = new Adder().add(sum, 1);
        }
        assertEquals(1000, sum);
    }
}
