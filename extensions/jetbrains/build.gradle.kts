plugins {
    id("java")
    kotlin("jvm") version "2.1.0"
    id("org.jetbrains.intellij.platform") version "2.2.1"
}

group = "dev.lazyshell"
// Overridden by the release workflow (-PpluginVersion=<tag without v>).
version = providers.gradleProperty("pluginVersion").getOrElse("0.1.0")

repositories {
    mavenCentral()
    intellijPlatform { defaultRepositories() }
}

dependencies {
    intellijPlatform {
        // Plugin compatible with every JetBrains IDE (only depends on the platform module).
        create("IC", "2024.3")
        // Autocomplete and validation of lazyshell.yml: JSON Schema on top of the YAML editor.
        bundledPlugins("org.jetbrains.plugins.yaml", "com.intellij.modules.json")
        pluginVerifier()
        testFramework(org.jetbrains.intellij.platform.gradle.TestFrameworkType.Platform)
    }
    testImplementation(kotlin("test"))
    // Platform tests (BasePlatformTestCase) are JUnit 3/4 style.
    testImplementation("junit:junit:4.13.2")
    testRuntimeOnly("org.junit.vintage:junit-vintage-engine:5.10.2")
}

kotlin { jvmToolchain(21) }

intellijPlatform {
    pluginVerification {
        ides { ide("IU", "2026.2") }
    }
    pluginConfiguration {
        name = "Lazyshell"
        ideaVersion {
            sinceBuild = "243"
            untilBuild = provider { null } // no upper bound: only stable platform APIs are used
        }
    }
}

tasks.test { useJUnitPlatform() }

// The JSON Schema of lazyshell.yml lives at the root of the repository (it also serves other editors).
tasks.processResources {
    from("../../schema") { into("schema") }
}

// The plugin has no settings page: skip the headless IDE launch that indexes them (it needs a display).
tasks.buildSearchableOptions { enabled = false }
