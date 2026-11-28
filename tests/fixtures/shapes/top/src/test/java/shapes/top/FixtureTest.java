package shapes.top;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;
import shapes.core.Area;
import shapes.core.Samples;

/** Uses the test fixtures of another module. */
class FixtureTest {
    @Test
    void areaOfTheSample() {
        assertEquals(18.0, Area.INSTANCE.square(Samples.side()));
    }
}
