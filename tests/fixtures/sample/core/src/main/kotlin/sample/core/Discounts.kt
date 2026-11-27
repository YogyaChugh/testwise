package sample.core

import java.util.Properties

object Discounts {
    private val table: Properties = Properties().apply {
        Discounts::class.java.getResourceAsStream("/sample/core/discounts.properties")!!.use { load(it) }
    }

    fun bulkPercent(): Int = table.getProperty("bulk").toInt()
}
