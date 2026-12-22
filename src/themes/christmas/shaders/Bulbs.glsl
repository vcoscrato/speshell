vec3 bulbColor(float i) {
    float k = mod(i, 5.0);
    return k < 0.5 ? theme.red : k < 1.5 ? theme.yellow : k < 2.5 ? theme.green : k < 3.5 ? theme.sky : theme.peach;
}
