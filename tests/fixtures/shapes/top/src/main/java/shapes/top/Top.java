package shapes.top;

import shapes.left.Left;
import shapes.right.Right;

public class Top {
    public static String summary() {
        return Left.area() + " " + Right.INSTANCE.label();
    }
}
