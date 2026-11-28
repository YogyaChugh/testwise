package shapes.base;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class UnitsTest {
    @Test
    void millimetresToCentimetres() {
        assertEquals(2.0, Units.toCm(20.0));
    }
}
