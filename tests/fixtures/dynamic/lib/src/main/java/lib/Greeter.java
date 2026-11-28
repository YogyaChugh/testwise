package lib;

public class Greeter {
    // String concatenation compiles to an invokedynamic call; that loads no class by a name.
    public static String greet(String name) {
        return "Hello, " + name;
    }
}
