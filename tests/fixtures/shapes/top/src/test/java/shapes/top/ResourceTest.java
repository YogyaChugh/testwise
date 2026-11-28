package shapes.top;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;
import java.nio.charset.StandardCharsets;

/** Compares with a file under src/test/resources. */
class ResourceTest {
    @Test
    void summaryIsAsExpected() throws Exception {
        try (var in = ResourceTest.class.getResourceAsStream("/expected-summary.txt")) {
            assertEquals(new String(in.readAllBytes(), StandardCharsets.UTF_8).trim(), Top.summary());
        }
    }
}
