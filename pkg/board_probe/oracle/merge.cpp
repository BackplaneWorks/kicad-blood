// The fork's own merge code behind the line protocol of board_probe.
#include <backplane_merge.h>
#include <algorithm>
#include <iostream>
using namespace BACKPLANE_MERGE;
using nlohmann::json;

static json rows( const std::vector<CONFLICT>& c )
{
    json out = json::array();
    for( const CONFLICT& x : c )
        out.push_back( { { "path", x.path }, { "base", x.base }, { "ours", x.ours }, { "theirs", x.theirs } } );
    return out;
}

int main()
{
    std::string line;
    while( std::getline( std::cin, line ) )
    {
        size_t tab = line.find( '\t' );
        std::string op = line.substr( 0, tab );
        json r = json::parse( line.substr( tab + 1 ) ), out;
        std::vector<CONFLICT> c;
        if( op == "rules.split" )
        {
            out = json::array();
            for( const RULES_PART& p : SplitRules( r["text"] ) )
                out.push_back( { { "key", p.key }, { "text", p.text } } );
        }
        else if( op == "rules.merge" )
        {
            std::string t = MergeRules( r["base"], r["ours"], r["theirs"], c );
            out = { { "text", t }, { "conflicts", rows( c ) } };
        }
        else if( op == "project.merge" )
        {
            json m = MergeJson( json::parse( r["base"].get<std::string>() ), json::parse( r["ours"].get<std::string>() ),
                                json::parse( r["theirs"].get<std::string>() ), c );
            out = { { "text", m.dump() }, { "conflicts", rows( c ) } };
        }
        else
        {
            // The checks EditCustomRules makes before it edits (api_handler_pcb.cpp).
            std::vector<std::string> gone = r["remove"];
            std::string where = r["insert"], before = r["insert_before"], error;
            RULE_INSERT at = where == "RIP_FIRST" ? RULE_INSERT::FIRST
                           : where == "RIP_BEFORE" ? RULE_INSERT::BEFORE : RULE_INSERT::LAST;
            if( at == RULE_INSERT::BEFORE )
            {
                bool in = false;
                for( const RULES_PART& p : SplitRules( r["text"] ) ) in |= p.key == "rule " + before;
                if( !in || std::count( gone.begin(), gone.end(), before ) )
                    error = "insert_before: no rule '" + before + "' in the rules file"
                            + ( in ? " after this request's removals" : "" );
            }
            out = { { "text", error.empty() ? EditRules( r["text"], r["upsert"], gone, at, before ) : "" }, { "error", error } };
        }
        std::cout << out.dump() << "\n";
    }
}
