package dev.lazyshell.ide.edit

import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.VirtualFile
import com.jetbrains.jsonSchema.extension.JsonSchemaFileProvider
import com.jetbrains.jsonSchema.extension.JsonSchemaProviderFactory
import com.jetbrains.jsonSchema.extension.SchemaType

/**
 * Applies the JSON Schema of `lazyshell.yml` (the copy under `schema/` of the repository, bundled
 * in the plugin) to the project file: completion of keys and values, documentation on hover,
 * and a warning on unknown keys or wrong types.
 */
class LazyshellSchemaProviderFactory : JsonSchemaProviderFactory {
    override fun getProviders(project: Project): List<JsonSchemaFileProvider> = listOf(Provider)

    private object Provider : JsonSchemaFileProvider {
        private val schema: VirtualFile? by lazy {
            JsonSchemaProviderFactory.getResourceFile(LazyshellSchemaProviderFactory::class.java, "/schema/lazyshell.schema.json")
        }

        override fun isAvailable(file: VirtualFile) = file.name == "lazyshell.yml" || file.name == "lazyshell.yaml"
        override fun getName() = "lazyshell.yml"
        override fun getSchemaFile(): VirtualFile? = schema
        override fun getSchemaType() = SchemaType.embeddedSchema
    }
}
