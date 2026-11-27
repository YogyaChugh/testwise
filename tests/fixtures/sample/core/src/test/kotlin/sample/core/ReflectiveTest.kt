package sample.core

import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Assertions.assertEquals

class ReflectiveTest {
    @Test
    fun pluginIsFoundByName() {
        val plugin = Class.forName("sample.core.Plugin").getDeclaredConstructor().newInstance()
        val name = plugin.javaClass.getMethod("name").invoke(plugin)
        assertEquals("standard", name)
    }
}
