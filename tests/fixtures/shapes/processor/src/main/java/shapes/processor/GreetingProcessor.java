package shapes.processor;

import java.io.IOException;
import java.io.Writer;
import java.util.Set;
import javax.annotation.processing.AbstractProcessor;
import javax.annotation.processing.RoundEnvironment;
import javax.annotation.processing.SupportedAnnotationTypes;
import javax.lang.model.SourceVersion;
import javax.lang.model.element.Element;
import javax.lang.model.element.TypeElement;
import shapes.annotations.Greet;

/** Writes a class X_Greeting for each class X marked @Greet. */
@SupportedAnnotationTypes("shapes.annotations.Greet")
public class GreetingProcessor extends AbstractProcessor {
    static final String SUFFIX = "!";

    @Override
    public SourceVersion getSupportedSourceVersion() {
        return SourceVersion.latestSupported();
    }

    @Override
    public boolean process(Set<? extends TypeElement> annotations, RoundEnvironment round) {
        for (Element element : round.getElementsAnnotatedWith(Greet.class)) {
            TypeElement type = (TypeElement) element;
            String pkg = processingEnv.getElementUtils().getPackageOf(type).getQualifiedName().toString();
            String name = type.getSimpleName() + "_Greeting";
            String text = type.getAnnotation(Greet.class).value() + SUFFIX;
            try (Writer out = processingEnv.getFiler().createSourceFile(pkg + "." + name, type).openWriter()) {
                out.write("package " + pkg + ";\n\npublic final class " + name + " {\n    public static String text() {\n        return \"" + text + "\";\n    }\n}\n");
            } catch (IOException e) {
                throw new RuntimeException(e);
            }
        }
        return true;
    }
}
