plugins {
    `java-library`
}

repositories {
    mavenCentral()
}

dependencies {
    // A library jar this build does not make, which keeps its name when its contents change, as a -SNAPSHOT or a local jar
    // does. It lies outside the project, as the Gradle cache does, so no changed file of the project points to it.
    testImplementation(files(rootProject.file("../libs/greeting.jar")))
    testImplementation(platform("org.junit:junit-bom:6.1.3"))
    testImplementation("org.junit.jupiter:junit-jupiter")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}

tasks.test {
    useJUnitPlatform()
}
