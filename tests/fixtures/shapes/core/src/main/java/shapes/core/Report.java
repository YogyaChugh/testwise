package shapes.core;

/** Java, using Kotlin in the same module. */
public class Report {
    public static String of(double side) {
        return "area=" + Area.INSTANCE.square(side);
    }
}
