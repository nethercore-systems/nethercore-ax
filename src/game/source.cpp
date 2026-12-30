// Linked against the parser already built by mlua-sys. No Luau objects cross the ABI.
#include "Luau/Parser.h"
#include <climits>
#include <cstring>
#include <string>
#include <string_view>
#include <vector>

namespace {
using namespace Luau;

// Report only scalar locations. The caller keeps the edits and owns all
// source storage. No runtime dependency on a separate lexer or compiler.
using Length = bool (*)(void*, unsigned, unsigned, unsigned, unsigned, unsigned);
using Granted = bool (*)(const void*, const char*, const char*, size_t);

struct Policy : AstVisitor {
    bool texture = false, stopped = false;
    unsigned hashes = 0, lengths = 0, suffix = 0;
    Length record = nullptr;
    Granted granted = nullptr;
    const void* grants = nullptr;
    void* output = nullptr;
    unsigned line = 0;
    const char* reason = nullptr;

    // Game exposes ax only as a frozen global. Account for every spelling
    // in the lexer as well, so an unvisited expression or ambiguous use
    // retains every hierarchy. The optional output starts with a NUL,
    // followed by NUL-terminated, parser-decoded literal IDs.
    char* reads = nullptr;
    size_t capacity = 0, used = 0;
    size_t tokens = 0, direct = 0;
    AstExprGlobal* fieldBase = nullptr;

    // Parentheses and type assertions do not make a literal read dynamic.
    // Follow only these transparent nodes. The VM owns all computed lookups.
    static AstExpr* value(AstExpr* expr) {
        for (;;) {
            if (auto group = expr->as<AstExprGroup>())
                expr = group->expr;
            else if (auto assertion = expr->as<AstExprTypeAssertion>())
                expr = assertion->expr;
            else
                return expr;
        }
    }

    bool visit(AstExprIndexName* field) override {
        auto base = (granted ? value(field->expr) : field->expr)->as<AstExprGlobal>();
        if (granted && base && !granted(grants, base->name.value, field->index.value, std::strlen(field->index.value)))
            return reject(field->location, "Unavailable Texture operation");
        if (base && base->name == "ax" && field->op == '.' && field->index != "nodes")
            fieldBase = base;
        return true;
    }

    bool visit(AstExprIndexExpr* field) override {
        if (!granted)
            return true;
        auto base = value(field->expr)->as<AstExprGlobal>();
        auto key = value(field->index)->as<AstExprConstantString>();
        if (base && key && (!key->value.size || !granted(grants, base->name.value, key->value.data, key->value.size)))
            return reject(field->location, "Unavailable Texture operation");
        return true;
    }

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
        // Only this exact callee can consume a nodes field. The visitor
        // reaches its global base before any argument, even for nested calls.
        auto field = call->func->as<AstExprIndexName>();
        auto base = field ? field->expr->as<AstExprGlobal>() : nullptr;
        if (reads && base && base->name == "ax" && field->index == "nodes" &&
            !call->self && call->args.size == 1) {
            auto id = call->args.data[0]->as<AstExprConstantString>();
            if (id && id->value.size && id->value.size < capacity - used &&
                !std::memchr(id->value.data, 0, id->value.size)) {
                std::memcpy(reads + used, id->value.data, id->value.size);
                used += id->value.size;
                reads[used++] = 0;
                fieldBase = base;
            }
        }
        return true;
    }
    static constexpr auto reservedClass = "Game reserves the name class";
    // Luau's inext increments a signed int. Keep the generator and its
    // initial index inside the loop. Only the exact callee may read ipairs.
    // A loop variable's typeof annotation can itself contain another loop.
    static constexpr auto ordered = "Game supports ordered arrays with for i, value in ipairs(items) do and text with utf8.codes(text) or string.gmatch(text, pattern). Use a numeric loop for explicit bounds";
    std::vector<AstExprGlobal*> iterators;

    bool visit(AstStatForIn* node) override {
        auto call = node->values.size == 1 ? node->values.data[0]->as<AstExprCall>() : nullptr;
        if (!call || call->self)
            return reject(node->location, ordered);
        // A local or a method could return a table and enable unordered
        // iteration. Only the frozen globals supply these iterators.
        if (auto field = call->func->as<AstExprIndexName>()) {
            auto base = field->expr->as<AstExprGlobal>();
            if (!texture && base &&
                ((base->name == "utf8" && field->index == "codes" && call->args.size == 1) ||
                 (base->name == "string" && field->index == "gmatch" && call->args.size == 2)))
                return true;
        }
        auto callee = call->func->as<AstExprGlobal>();
        if (!callee || callee->name != "ipairs" || call->args.size != 1)
            return reject(node->location, ordered);
        iterators.push_back(callee);
        return true;
    }
    bool visit(AstExprGlobal* node) override {
        if (granted && !granted(grants, node->name.value, nullptr, 0))
            return reject(node->location, "Unavailable Texture global");
        if (node->name == "ax") {
            if (node != fieldBase)
                reads = nullptr;
            ++direct;
            fieldBase = nullptr;
        }
        if (node->name == "ipairs") {
            if (iterators.empty() || iterators.back() != node)
                return reject(node->location, "Use ipairs directly in for i, value in ipairs(items) do");
            iterators.pop_back();
        }
        return true;
    }
    bool visit(AstStatClass* node) override { return reject(node->location, reservedClass); }
    bool visit(AstExprUnary* node) override {
        if (node->op != AstExprUnary::Op::Len)
            return true;
        if (texture)
            return reject(node->location, "Texture does not support #");
        ++lengths;
        const Location& span = node->location;
        if (record && !record(output, suffix, span.begin.line, span.begin.column, span.end.line, span.end.column))
            stopped = true;
        return !stopped;
    }
    bool arithmetic(AstExprBinary::Op op, Location location) {
        return op != AstExprBinary::Op::Pow || reject(location,
            "Game does not support ^ or ^=. Use x * x for a square or math.pow(x, n) for powers. For bit flags use bit32.lshift(1, n) with n from 0 to 31. See docs/luau-reference.md in the AX repository.");
    }
    bool visit(AstExprBinary* node) override { return arithmetic(node->op, node->location); }
    bool visit(AstStatCompoundAssign* node) override { return arithmetic(node->op, node->location); }
};
} // namespace

// Return 0 for admitted, positive for policy refusal, negative for parse failure.
// A refusal points only to a static diagnostic, never a token or AST allocation.
extern "C" int ax_parse(const char* text, size_t size, unsigned* comments, size_t lines, unsigned* header, const char** reason,
                        char* reads, size_t* length, bool texture, Length record, void* output,
                        Granted granted, const void* grants) noexcept {
    try {
        Allocator allocator;
        AstNameTable names(allocator);
        Policy policy;
        policy.texture = texture;
        policy.record = record;
        policy.output = output;
        policy.granted = granted;
        policy.grants = grants;
        if (*length) {
            policy.reads = reads;
            policy.capacity = *length;
            reads[policy.used++] = 0;
        }
        // The AST doesn't visit every binding or attribute. Use upstream tokens for those.
        Lexer lexer(text, size, names);
        for (;;) {
            const Lexeme& token = lexer.next(false, true);
            if (token.type == Lexeme::Eof)
                break;
            if (token.type == Lexeme::Comment && token.location.begin.line < lines)
                comments[token.location.begin.line] = token.location.begin.column + 1;
            if (token.type == '#')
                ++policy.hashes;
            if (token.type == Lexeme::Name) {
                std::string_view name(token.name);
                if (name == "ax")
                    ++policy.tokens;
                if (name == "require" || name == "loadstring" || name == "loadfile" || name == "dofile")
                    policy.reject(token.location, "Game reserves require, loadstring, loadfile and dofile. Use --@import for project modules");
                if (name == "class")
                    policy.reject(token.location, Policy::reservedClass);
            }
            if (token.type == Lexeme::Attribute || token.type == Lexeme::AttributeOpen)
                policy.reject(token.location, "Game does not support attributes");
        }
        auto result = Parser::parse(text, size, names, allocator);
        if (!result.errors.empty())
            return -int(result.errors.front().getLocation().begin.line + 1);
        for (const auto& comment : result.hotcomments) {
            if (comment.header)
                *header = comment.location.end.line + 1;
            auto directive = std::string_view(comment.content);
            auto first = directive.find_first_not_of(" \t\r\n\v\f");
            if (first == std::string_view::npos)
                continue;
            directive.remove_prefix(first);
            auto name = directive.substr(0, directive.find_first_of(" \t\r\n\v\f"));
            if (name == "optimize" || name == "native")
                policy.reject(comment.location, "Game does not support --!optimize or --!native directives");
        }
        // Choose a chunk-local identifier that cannot be captured by a
        // user binding, including names in nested scopes and type annotations.
        if (policy.hashes && record)
            while (names.get(("__ax_len" + std::to_string(policy.suffix)).c_str()).value)
                ++policy.suffix;
        result.root->visit(&policy);
        // No native length operator may survive a missed AST traversal.
        if (policy.stopped || (!policy.reason && policy.hashes != policy.lengths))
            return INT_MIN;
        *length = policy.reads && policy.tokens == policy.direct ? policy.used : 0;
        *reason = policy.reason;
        return int(policy.line);
    } catch (...) {
        return INT_MIN;
    }
}
