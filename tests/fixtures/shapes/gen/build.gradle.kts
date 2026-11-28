// Generated sources: the annotation processor of :processor writes Hello_Greeting, which the test reaches.
plugins {
    `java-library`
}

dependencies {
    compileOnly(project(":annotations"))
    annotationProcessor(project(":processor"))
    testImplementation(platform("org.junit:junit-bom:6.1.3"))
    testImplementation("org.junit.jupiter:junit-jupiter")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}

tasks.test {
    useJUnitPlatform()
}
