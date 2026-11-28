package shapes.core

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class AreaTest {
    @Test
    fun squareIsScaled() {
        assertEquals(18.0, Area.square(3.0))
    }
}
