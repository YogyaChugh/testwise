package app;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

/** Loads a class by a name built at run time: no class file of this test names lib.Echo. */
class ByNameTest {
    @Test
    void loadsAClassByName() throws Exception {
        Class<?> type = Class.forName(String.join(".", "lib", "Echo"));
        Object echo = type.getDeclaredConstructor().newInstance();
        assertEquals("abab", type.getMethod("echo", String.class).invoke(echo, "ab"));
    }
}
