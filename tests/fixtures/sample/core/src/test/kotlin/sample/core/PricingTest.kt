package sample.core

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class PricingTest {
    @Test
    fun taxIsAddedToTheAmount() {
        assertEquals(300, Pricing.withTax(250))
    }

    @Test
    fun totalMultipliesByQuantity() {
        assertEquals(900, Pricing.total(TestData.UNIT_CENTS, 3))
    }

    @Test
    fun maxQuantityComesFromTheBaseModule() {
        assertEquals(5, Pricing.maxQuantity())
    }
}
