// Linked against the parser already built by mlua-sys. No Luau objects cross the ABI.
#include "Luau/Parser.h"
#include <climits>
#include <string_view>
#include <vector>

namespace {
using namespace Luau;

struct Policy : AstVisitor {
    unsigned line = 0;
    const char* reason = nullptr;

    bool reject(Location location, const char* message) {
        if (!line || location.begin.line + 1 < line) {
            line = location.begin.line + 1;
            reason = message;
        }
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
    static constexpr auto reservedClass = "Game reserves the name class";
    static constexpr auto backticks = "Game does not support backtick strings. Use quoted strings";
    // Luau's inext increments a signed int. Keep the generator and its
    // initial index inside the loop. Only the exact callee may read ipairs.
    // A loop variable's typeof annotation can itself contain another loop.
    static constexpr auto ordered = "Game supports ordered arrays with for i, value in ipairs(items) do. Use a numeric loop for explicit bounds";
    std::vector<AstExprGlobal*> iterators;

    bool visit(AstStatForIn* node) override {
        auto call = node->values.size == 1 ? node->values.data[0]->as<AstExprCall>() : nullptr;
        auto callee = call && call->args.size == 1 ? call->func->as<AstExprGlobal>() : nullptr;
        if (!callee || callee->name != "ipairs")
            return reject(node->location, ordered);
        iterators.push_back(callee);
        return true;
    }
    bool visit(AstExprGlobal* node) override {
        if (node->name == "ipairs") {
            if (iterators.empty() || iterators.back() != node)
                return reject(node->location, "Use ipairs directly in for i, value in ipairs(items) do");
            iterators.pop_back();
        }
        return true;
    }
    bool visit(AstStatClass* node) override { return reject(node->location, reservedClass); }
    bool visit(AstExprInterpString* node) override { return reject(node->location, backticks); }
    bool visit(AstExprUnary* node) override {
        return node->op != AstExprUnary::Op::Len || reject(node->location, "Game does not support #. Use ipairs for ordered arrays, an explicit count for gaps or string.len for bytes");
    }
    bool arithmetic(AstExprBinary::Op op, Location location) {
        return op != AstExprBinary::Op::Pow || reject(location,
            "Game does not support ^ or ^=. For bit flags use bit32.lshift(1, n) with n from 0 to 31. See Game.md for numbers and masks.");
    }
    bool visit(AstExprBinary* node) override { return arithmetic(node->op, node->location); }
    bool visit(AstStatCompoundAssign* node) override { return arithmetic(node->op, node->location); }
};
} // namespace

// Return 0 for admitted, positive for policy refusal, negative for parse failure.
// A refusal points only to a static diagnostic, never a token or AST allocation.
extern "C" int ax_parse(const char* text, size_t size, unsigned* comments, size_t lines, const char** reason) noexcept {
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
                if (name == "require" || name == "loadstring" || name == "loadfile" || name == "dofile")
                    policy.reject(token.location, "Game reserves require, loadstring, loadfile and dofile. Use --@import for project modules");
                if (name == "class")
                    policy.reject(token.location, Policy::reservedClass);
            }
            if (token.type == Lexeme::InterpStringSimple)
                policy.reject(token.location, Policy::backticks);
            if (token.type == Lexeme::Attribute || token.type == Lexeme::AttributeOpen)
                policy.reject(token.location, "Game does not support attributes");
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
                policy.reject(comment.location, "Game does not support --!optimize or --!native directives");
        }
        result.root->visit(&policy);
        *reason = policy.reason;
        return int(policy.line);
    } catch (...) {
        return INT_MIN;
    }
}
