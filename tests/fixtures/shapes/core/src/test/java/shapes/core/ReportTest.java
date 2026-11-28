package shapes.core;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class ReportTest {
    @Test
    void reportsTheAreaOfTheSample() {
        assertEquals("area=18.0", Report.of(Samples.side()));
    }
}
