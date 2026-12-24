allprojects {
    repositories {
        google()
        mavenCentral()
    }
}

val newBuildDir: Directory = rootProject.layout.buildDirectory.dir("../../build").get()
rootProject.layout.buildDirectory.value(newBuildDir)

subprojects {
    val newSubprojectBuildDir: Directory = newBuildDir.dir(project.name)
    project.layout.buildDirectory.value(newSubprojectBuildDir)
    afterEvaluate {
        extensions.findByName("android")?.let { ext ->
            val method = ext.javaClass.methods.firstOrNull {
                it.name == "setCompileSdkVersion" && it.parameterTypes.contentEquals(arrayOf(Int::class.javaPrimitiveType))
            } ?: ext.javaClass.methods.firstOrNull {
                it.name == "compileSdkVersion" && it.parameterTypes.contentEquals(arrayOf(Int::class.javaPrimitiveType))
            }
            method?.invoke(ext, 36)
        }
    }
}

tasks.register<Delete>("clean") {
    delete(rootProject.layout.buildDirectory)
}
