package lib;

/** Found through META-INF/services: no class names it. */
public class LoudPlugin implements Plugin {
    @Override
    public String name(String input) {
        return Shout.shout(input);
    }
}
