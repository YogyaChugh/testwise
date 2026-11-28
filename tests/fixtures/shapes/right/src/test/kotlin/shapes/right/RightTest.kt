package shapes.right

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class RightTest {
    @Test
    fun label() {
        assertEquals("area=8.0", Right.label())
    }
}
