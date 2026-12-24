// Read-only KiMath reference for the straight-track rows in router_oracle.py.
// Link the reference fork's seg.cpp, never the Blood engine.
#include <geometry/seg.h>
#include <iostream>

int main()
{
    int ax, ay, bx, by, widthA, cx, cy, dx, dy, widthB, gap;
    while (std::cin >> ax >> ay >> bx >> by >> widthA >> cx >> cy >> dx >> dy >> widthB >> gap)
    {
        if (widthA <= 0 || widthB <= 0 || gap < 0)
            return 2;

        const SEG a(VECTOR2I(ax, ay), VECTOR2I(bx, by));
        const SEG b(VECTOR2I(cx, cy), VECTOR2I(dx, dy));
        // shape_collisions.cpp adds the second half-width rounded down.
        // SHAPE_SEGMENT::Collide rounds the first half-width up.
        const int limit = gap + (widthA + 1) / 2 + widthB / 2;
        const auto distance = b.A == b.B ? a.SquaredDistance(b.A) : a.SquaredDistance(b);
        std::cout << (distance == 0 || distance < SEG::Square(limit) ? '1' : '0');
    }
    return std::cin.eof() ? 0 : 2;
}
