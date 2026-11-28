package app;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.util.ArrayList;
import java.util.List;
import java.util.ServiceLoader;
import lib.Plugin;
import org.junit.jupiter.api.Test;

/** Finds its plugin through ServiceLoader: it names the interface, never the class that implements it. */
class ServiceTest {
    @Test
    void findsThePluginThroughServiceLoader() {
        List<String> names = new ArrayList<>();
        for (Plugin plugin : ServiceLoader.load(Plugin.class)) {
            names.add(plugin.name("hi"));
        }
        assertEquals(List.of("HI!"), names);
    }
}
