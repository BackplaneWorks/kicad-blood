// The original Clipper2 behind the same list of numbers as pkg/clip_probe.
#include <cmath>
#include <cstdio>
#include "clipper2/clipper.h"
using namespace Clipper2Lib;

static long long Next()
{
    long long v = 0;
    return scanf( "%lld", &v ) == 1 ? v : 0;
}

static Paths64 Rings()
{
    Paths64 out( Next() );

    for( Path64& ring : out )
    {
        size_t n = Next();

        while( n-- )
        {
            long long x = Next(), y = Next();
            ring.emplace_back( x, y );
        }
    }

    return out;
}

static void Write( const PolyPath64& node, int level )
{
    if( level )
    {
        printf( "%d", level );

        for( const Point64& p : node.Polygon() )
            printf( " %lld %lld", (long long) p.x, (long long) p.y );

        puts( "" );
    }

    for( const auto& kid : node )
        Write( *kid, level + 1 );
}

int main()
{
    while( long long kind = Next() )
    {
        PolyTree64 tree;

        if( kind == 1 )
        {
            const ClipType how[] = { ClipType::Union, ClipType::Difference, ClipType::Intersection, ClipType::Xor };
            long long      type = Next();
            Clipper64      c;
            Paths64        a = Rings(), b = Rings();
            c.AddSubject( a );
            c.AddClip( b );
            c.Execute( how[type], FillRule::NonZero, tree );
        }
        else
        {
            long long corners = Next(), by = Next(), segs = Next(), twice = Next(), groups = Next();
            JoinType  join = corners == 0 ? JoinType::Square : corners == 1 ? JoinType::Round : JoinType::Miter;
            ClipperOffset o;

            while( groups-- )
                o.AddPaths( Rings(), join, kind == 3 ? EndType::Butt : EndType::Polygon );

            o.ArcTolerance( std::abs( (int) by ) * ( 1.0 - cos( M_PI / std::max( 6, (int) segs ) ) ) );
            o.MiterLimit( corners == 3 ? 10 : 2 );
            o.NonNegativeInput( kind == 2 );

            if( twice )
            {
                Paths64 paths;
                o.Execute( by, paths );
                Clipper64 c;
                c.PreserveCollinear( false );
                c.AddSubject( paths );
                c.Execute( ClipType::Union, FillRule::Positive, tree );
            }
            else
            {
                o.Execute( by, tree );
            }
        }

        Write( tree, 0 );
        puts( "-" );
    }
}
