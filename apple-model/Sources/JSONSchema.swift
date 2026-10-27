import Foundation
import FoundationModels

/// Builds a FoundationModels schema from a JSON schema at run time.
///
/// The `@Generable` macro needs a compiler plugin that Command Line Tools
/// do not have, and it could not describe a schema only known at run time
/// anyway, so this uses the dynamic API. It covers what tool parameters
/// use in practice: objects, strings, numbers, integers, booleans, arrays,
/// enums and anyOf. Anything else (such as `$ref`) falls back to a string.
struct SchemaBuilder {
    /// Dynamic schemas must have unique names; a counter keeps nested objects apart.
    private var counter = 0

    private mutating func nextName(_ hint: String) -> String {
        counter += 1
        return "\(hint)\(counter)"
    }

    /// The schema of a tool's arguments. A tool without parameters gets an empty object.
    static func arguments(of schema: [String: Any]?, tool: String) throws -> GenerationSchema {
        var builder = SchemaBuilder()
        let root = builder.node(schema ?? ["type": "object", "properties": [String: Any]()], hint: "Arguments", description: nil)
        return try GenerationSchema(root: root, dependencies: [])
    }

    private mutating func node(_ schema: [String: Any], hint: String, description: String?) -> DynamicGenerationSchema {
        let description = (schema["description"] as? String) ?? description

        if let options = schema["enum"] as? [Any] {
            let strings = options.map { "\($0)" }
            return DynamicGenerationSchema(name: nextName(hint), description: description, anyOf: strings)
        }
        for key in ["anyOf", "oneOf"] {
            if let branches = schema[key] as? [[String: Any]], !branches.isEmpty {
                let nodes = branches.map { node($0, hint: hint, description: nil) }
                return DynamicGenerationSchema(name: nextName(hint), description: description, anyOf: nodes)
            }
        }

        // "type" may be a list such as ["string", "null"]; take the first non-null one.
        var type = schema["type"] as? String
        if let list = schema["type"] as? [String] { type = list.first { $0 != "null" } }
        if type == nil, schema["properties"] != nil { type = "object" }

        switch type {
        case "object":
            let required = Set(schema["required"] as? [String] ?? [])
            let properties = (schema["properties"] as? [String: Any]) ?? [:]
            let members: [DynamicGenerationSchema.Property] = properties.keys.sorted().map { key in
                let child = node(properties[key] as? [String: Any] ?? [:], hint: key, description: nil)
                let childDescription = (properties[key] as? [String: Any])?["description"] as? String
                return DynamicGenerationSchema.Property(
                    name: key, description: childDescription, schema: child, isOptional: !required.contains(key))
            }
            return DynamicGenerationSchema(name: nextName(hint), description: description, properties: members)
        case "array":
            let item = node(schema["items"] as? [String: Any] ?? [:], hint: hint + "Item", description: nil)
            return DynamicGenerationSchema(
                arrayOf: item, minimumElements: schema["minItems"] as? Int, maximumElements: schema["maxItems"] as? Int)
        case "integer": return DynamicGenerationSchema(type: Int.self)
        case "number": return DynamicGenerationSchema(type: Double.self)
        case "boolean": return DynamicGenerationSchema(type: Bool.self)
        default: return DynamicGenerationSchema(type: String.self)
        }
    }
}
