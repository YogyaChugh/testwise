package sample.core

import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Assertions.assertEquals

class DiscountsTest {
    @Test
    fun bulkDiscountIsTenPercent() {
        assertEquals(10, Discounts.bulkPercent())
    }
}
