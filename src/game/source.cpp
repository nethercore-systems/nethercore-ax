// Linked against the parser already built by mlua-sys. No Luau objects cross the ABI.
#include "Luau/Parser.h"
#include <climits>
#include <string_view>

namespace {
using namespace Luau;

struct Policy : AstVisitor {
    unsigned line = 0;

    bool reject(Location location) {
        if (!line || location.begin.line + 1 < line)
            line = location.begin.line + 1;
        return false;
    }

    // Source restrictions also apply to expressions erased by typeof.
    bool visit(AstType*) override { return true; }
    bool visit(AstTypePack*) override { return true; }
    bool visit(AstExprCall* call) override {
        // Luau 0.748 walks the callee and values, but not explicit method type arguments.
        for (const auto& arg : call->typeArguments) {
            if (arg.type)
                arg.type->visit(this);
            else
                arg.typePack->visit(this);
        }
        return true;
    }
    bool visit(AstStatForIn* node) override { return reject(node->location); }
    bool visit(AstStatClass* node) override { return reject(node->location); }
    bool visit(AstExprInterpString* node) override { return reject(node->location); }
    bool visit(AstExprUnary* node) override {
        return node->op != AstExprUnary::Op::Len || reject(node->location);
    }
    bool arithmetic(AstExprBinary::Op op, Location location) {
        using Op = AstExprBinary::Op;
        return (op != Op::Mod && op != Op::Pow) || reject(location);
    }
    bool visit(AstExprBinary* node) override { return arithmetic(node->op, node->location); }
    bool visit(AstStatCompoundAssign* node) override { return arithmetic(node->op, node->location); }
};
} // namespace

// Return 0 for admitted, positive for policy refusal, negative for parse failure.
extern "C" int ax_parse(const char* text, size_t size, unsigned* comments, size_t lines) noexcept {
    try {
        Allocator allocator;
        AstNameTable names(allocator);
        Policy policy;
        // The AST erases some spellings (including backticks without substitutions)
        // and doesn't visit every binding or attribute. Use upstream tokens for those.
        Lexer lexer(text, size, names);
        for (;;) {
            const Lexeme& token = lexer.next(false, true);
            if (token.type == Lexeme::Eof)
                break;
            if (token.type == Lexeme::Comment && token.location.begin.line < lines)
                comments[token.location.begin.line] = token.location.begin.column + 1;
            if (token.type == Lexeme::Name) {
                std::string_view name(token.name);
                if (name == "require" || name == "loadstring" || name == "loadfile" || name == "dofile" || name == "class")
                    policy.reject(token.location);
            }
            if (token.type == Lexeme::InterpStringSimple || token.type == Lexeme::Attribute || token.type == Lexeme::AttributeOpen)
                policy.reject(token.location);
        }
        auto result = Parser::parse(text, size, names, allocator);
        if (!result.errors.empty())
            return -int(result.errors.front().getLocation().begin.line + 1);
        for (const auto& comment : result.hotcomments) {
            auto directive = std::string_view(comment.content);
            auto first = directive.find_first_not_of(" \t\r\n\v\f");
            if (first == std::string_view::npos)
                continue;
            directive.remove_prefix(first);
            auto name = directive.substr(0, directive.find_first_of(" \t\r\n\v\f"));
            if (name == "optimize" || name == "native")
                policy.reject(comment.location);
        }
        result.root->visit(&policy);
        return int(policy.line);
    } catch (...) {
        return INT_MIN;
    }
}
